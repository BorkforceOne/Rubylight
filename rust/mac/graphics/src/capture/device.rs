//! Display and GPU descriptor attached to a capture or probe session.

use super::adapters::{self, Display};
use anyhow::{Context, Result, ensure};
use butterpollo_media_policy::hdr::Metadata;
use std::sync::Arc;

#[derive(Clone)]
pub struct Device {
    pub display: Arc<Display>,
    pub vendor: u32,
    pub(crate) luid: (u32, i32),
    refresh_mhz: u32,
    display_id: u32,
    pub(super) hdr: bool,
    pub(crate) yuv: Option<super::Yuv420>,
    pub(super) virtual_display: bool,
}

impl Device {
    pub fn for_display(name: &str, adapter_name: &str, pnp_id: &str) -> Result<Self> {
        // Bind size, identity and refresh to the same topology snapshot during a mode change.
        let monitors = rubylight_mac_display::display::monitors()?;
        let displays = adapters::describe(&monitors);
        let mut display = adapters::select_display(&displays, name)?
            .cloned()
            .context("No display is available for capture")?;
        let gpu = adapters::stream_choice(adapter_name, pnp_id)?;
        if let Some(gpu) = &gpu {
            display.adapter.clone_from(&gpu.name);
        }
        let monitor = &monitors[display.output_index as usize];
        Ok(Self {
            vendor: gpu.as_ref().map_or(0, |gpu| gpu.vendor),
            luid: gpu.as_ref().map_or((0, 0), |gpu| gpu.luid),
            display: Arc::new(display),
            refresh_mhz: monitor.refresh_mhz(),
            display_id: monitor.core_graphics_id(),
            virtual_display: monitor.is_rubylight(),
            hdr: false,
            yuv: None,
        })
    }

    pub fn for_probe(_name: &str, adapter_name: &str, pnp_id: &str) -> Result<Self> {
        let gpu = adapters::stream_choice(adapter_name, pnp_id)?;
        Ok(Self {
            display: Arc::new(Display {
                adapter: gpu.as_ref().map(|gpu| gpu.name.clone()).unwrap_or_default(),
                ..Display::default()
            }),
            vendor: gpu.as_ref().map_or(0, |gpu| gpu.vendor),
            luid: gpu.as_ref().map_or((0, 0), |gpu| gpu.luid),
            ..Self::none()
        })
    }

    pub fn none() -> Self {
        Self {
            display: Arc::default(),
            vendor: 0,
            luid: (0, 0),
            refresh_mhz: 0,
            display_id: 0,
            virtual_display: false,
            hdr: false,
            yuv: None,
        }
    }

    pub fn expect_menu(&self, _expected: bool) {}

    pub fn luid(&self) -> Result<(u32, i32)> {
        Ok(self.luid)
    }

    /// Stable identifier for every capture on the same GPU.
    pub fn key(&self) -> usize {
        (self.luid.0 as usize) << 16 | self.luid.1 as u16 as usize
    }

    pub fn hdr_metadata(&self) -> Metadata {
        Metadata::default()
    }

    pub fn sdr_white_nits(&self) -> f32 {
        203.0
    }

    pub fn refresh_hz(&self) -> Option<u32> {
        (self.refresh_mhz > 0).then(|| self.refresh_mhz.saturating_add(500) / 1000)
    }

    pub fn display_in_hdr(&self) -> Option<bool> {
        Some(self.hdr)
    }
}

/// SCStream keeps scaling to its configured size after a mode change. Watch the actual
/// display mode independently, including refresh-only changes and display rotation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Mode {
    pub(super) display: u32,
    width: usize,
    height: usize,
    refresh_mhz: u32,
    rotation: i32,
}

impl Mode {
    pub(super) fn current(gpu: &Device) -> Result<Self> {
        let mode = Self::read(gpu.display_id)?;
        ensure!(
            (mode.width, mode.height) == (gpu.display.width as usize, gpu.display.height as usize)
                && (mode.refresh_mhz == 0 || mode.refresh_mhz == gpu.refresh_mhz),
            "The display mode changed while opening capture"
        );
        Ok(mode)
    }

    pub(super) fn check(&self) -> Result<()> {
        ensure!(
            Self::read(self.display)? == *self,
            "The captured display changed mode"
        );
        Ok(())
    }

    fn read(display: u32) -> Result<Self> {
        use objc2_core_graphics::CGDisplayRotation;
        ensure!(
            rubylight_mac_display::display::is_active(display),
            "The captured display is no longer active"
        );
        let (width, height, refresh_mhz) = rubylight_mac_display::display::current_timing(display)
            .context("The captured display lost its mode")?;
        Ok(Self {
            display,
            width: width as usize,
            height: height as usize,
            refresh_mhz,
            rotation: CGDisplayRotation(display).round() as i32,
        })
    }
}
