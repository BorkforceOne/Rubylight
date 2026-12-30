//! What a capture says of the display it shows and the GPU its stream encodes on.
use super::adapters::{self, Display};
use anyhow::{Context, Result};
use butterpollo_media_policy::hdr::Metadata;
use rubylight_linux_io::input::CursorAt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

/// The display's colour and rate, kept current by its capture.
#[derive(Clone, Copy, Debug)]
pub(super) struct Shown {
    pub hdr: Option<bool>,
    pub metadata: Metadata,
    pub white_nits: f32,
    pub refresh_mhz: u32,
    pub cursor: Option<CursorAt>,
}
impl Default for Shown {
    fn default() -> Self {
        Self {
            hdr: Some(false),
            metadata: Metadata::default(),
            white_nits: 203.,
            refresh_mhz: 0,
            cursor: None,
        }
    }
}
#[derive(Clone)]
pub struct Device {
    pub display: Arc<Display>,
    /// PCI vendor; 0 where there is no GPU.
    pub vendor: u32,
    /// PCI product of the selected encoder, independent of the display's GPU.
    pub(crate) pci_device: u32,
    /// The GPU, as [`adapters::Gpu::luid`] names it.
    pub(crate) luid: (u32, i32),
    /// `/dev/dri/renderD*` of the GPU.
    pub(crate) node: Option<std::path::PathBuf>,
    pub(super) shown: Arc<Mutex<Shown>>,
    /// A passing refusal affects just this capture, shared by its pictures.
    retry_memory: Arc<std::sync::atomic::AtomicBool>,
}
/// The live captures, by display.
static LIVE: Mutex<Vec<(String, Weak<Mutex<Shown>>)>> = Mutex::new(Vec::new());
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Device {
    /// The device for a stream of the display `name` with the GPU the settings choose. Without
    /// any GPU the software encoder still works.
    pub fn for_display(name: &str, adapter_name: &str, pnp_id: &str) -> Result<Self> {
        use rubylight_linux_desktop::gamescope;
        let mut display = if name == gamescope::OUTPUT {
            let game = gamescope::current()?
                .ok_or_else(|| anyhow::anyhow!("The game's display has closed"))?;
            Display {
                device_id: name.into(),
                display_name: name.into(),
                friendly_name: "gamescope".into(),
                width: game.width,
                height: game.height,
                refresh_mhz: game.fps.saturating_mul(1000),
                ..Display::default()
            }
        } else {
            anyhow::ensure!(
                !gamescope::reserved(),
                "Desktop capture is disabled while gamescope runs"
            );
            let displays = adapters::displays()?;
            adapters::select_display(&displays, name)?
                .cloned()
                .unwrap_or_default()
        };
        let gpu = adapters::stream_choice(adapter_name, pnp_id)?;
        if let Some(gpu) = &gpu {
            display.adapter.clone_from(&gpu.name);
        }
        let shown = Shown {
            refresh_mhz: display.refresh_mhz,
            ..Shown::default()
        };
        let device = Self {
            vendor: gpu.as_ref().map_or(0, |gpu| gpu.vendor),
            pci_device: gpu.as_ref().map_or(0, |gpu| gpu.device),
            luid: gpu.as_ref().map_or((0, 0), |gpu| gpu.luid),
            node: gpu.and_then(|gpu| gpu.node),
            retry_memory: Arc::default(),
            shown: Arc::new(Mutex::new(shown)),
            display: Arc::new(display),
        };
        let mut live = lock(&LIVE);
        live.retain(|(_, shown)| shown.strong_count() > 0);
        live.push((
            device.display.display_name.clone(),
            Arc::downgrade(&device.shown),
        ));
        Ok(device)
    }
    /// Linux chooses encoders by render node. Startup probes run without contacting the
    /// compositor or publishing a fake display, even before a desktop is available.
    pub fn for_probe(_name: &str, adapter_name: &str, pnp_id: &str) -> Result<Self> {
        let gpu = adapters::stream_choice(adapter_name, pnp_id)?;
        Ok(Self {
            display: Arc::new(Display {
                adapter: gpu.as_ref().map(|gpu| gpu.name.clone()).unwrap_or_default(),
                ..Display::default()
            }),
            vendor: gpu.as_ref().map_or(0, |gpu| gpu.vendor),
            pci_device: gpu.as_ref().map_or(0, |gpu| gpu.device),
            luid: gpu.as_ref().map_or((0, 0), |gpu| gpu.luid),
            node: gpu.and_then(|gpu| gpu.node),
            retry_memory: Arc::default(),
            shown: Arc::default(),
        })
    }
    /// A software encoder that needs neither a GPU nor a public display.
    pub fn none() -> Self {
        Self {
            display: Arc::default(),
            vendor: 0,
            pci_device: 0,
            luid: (0, 0),
            node: None,
            retry_memory: Arc::default(),
            shown: Arc::default(),
        }
    }
    /// Linux composes the menu from the overlay itself. No separate shader cache
    /// needs priming when a client first enables it.
    pub fn expect_menu(&self, _expected: bool) {}

    /// FFmpeg could otherwise open the first GPU when the selected one has no render node.
    pub(crate) fn render_node(&self) -> Result<&str> {
        let node = self
            .node
            .as_ref()
            .context("the selected GPU has no render node")?;
        if adapters::render_slot(node) != Some(self.luid) {
            return Err(crate::device_loss::DeviceLost(libc::ENODEV).into());
        }
        node.to_str().context("invalid render node name")
    }
    /// The selected PCI slot, also used to locate the render node for stall probes.
    pub fn luid(&self) -> Result<(u32, i32)> {
        self.node
            .as_ref()
            .map(|_| self.luid)
            .ok_or_else(|| anyhow::anyhow!("no render node for this capture"))
    }
    pub(crate) fn retry_memory(&self) {
        self.retry_memory
            .store(true, std::sync::atomic::Ordering::Release);
    }
    pub(crate) fn through_memory(&self) -> bool {
        use super::route::{self, Import, Maker};
        self.retry_memory.load(std::sync::atomic::Ordering::Acquire)
            || route::import(self.key(), Maker::Capture) == Import::Refused
    }
    /// The same for every capture on one GPU.
    pub fn key(&self) -> usize {
        (self.luid.0 as usize) << 16 | self.luid.1 as u16 as usize
    }
    pub fn hdr_metadata(&self) -> Metadata {
        lock(&self.shown).metadata
    }
    pub fn sdr_white_nits(&self) -> f32 {
        lock(&self.shown).white_nits
    }
    pub fn refresh_hz(&self) -> Option<u32> {
        hertz(lock(&self.shown).refresh_mhz)
    }
    pub fn display_in_hdr(&self) -> Option<bool> {
        lock(&self.shown).hdr
    }
    /// Input uses desktop coordinates. The pointer in a capture is in output pixels.
    pub(super) fn screen_cursor(
        &self,
        showing: bool,
        [x, y]: [i32; 2],
        [hot_x, hot_y]: [i32; 2],
        (width, height): (u32, u32),
    ) -> CursorAt {
        let display = &self.display;
        let point = |origin: i32, offset: i32, hot: i32, pixels: u32, logical: i32| {
            f64::from(origin)
                + (f64::from(offset) + f64::from(hot)) * f64::from(logical)
                    / f64::from(pixels.max(1))
        };
        CursorAt {
            showing,
            x: point(display.x, x, hot_x, width, display.logical.0),
            y: point(display.y, y, hot_y, height, display.logical.1),
        }
    }
    pub(super) fn update(&self, change: impl FnOnce(&mut Shown)) {
        change(&mut lock(&self.shown));
    }
}
fn hertz(millihertz: u32) -> Option<u32> {
    (millihertz > 0).then(|| (millihertz + 500) / 1000)
}
pub(super) fn published_refresh_hz(name: &str) -> Option<u32> {
    let live = lock(&LIVE);
    let shown = live
        .iter()
        .rev()
        .filter(|(other, _)| other == name)
        .find_map(|(_, shown)| shown.upgrade())?;
    let refresh = lock(&shown).refresh_mhz;
    hertz(refresh)
}

/// Only a capture that sees the cursor separately knows where it is. Never read a
/// different output or assume that a composited cursor is hidden.
pub fn cursor_at(output: &str) -> Option<CursorAt> {
    let live = lock(&LIVE);
    live.iter()
        .rev()
        .filter(|(name, _)| name == output)
        .find_map(|(_, shown)| lock(shown.upgrade()?.as_ref()).cursor)
}
