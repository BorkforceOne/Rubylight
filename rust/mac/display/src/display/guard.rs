//! A stream's lease on a physical display or an owned, resizable SDR virtual display.

use super::virtual_display::{self, owner::Owner};
use super::{
    Monitor, Timing, Topology, VirtualDisplay, VirtualOptions, modes, node_of, timing_matches_exact,
};
use crate::lock;
use anyhow::{Context, Result, bail};
use butterpollo_media_policy::{framegen::Rate, topology::Node};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayStatus {
    pub swap_chain: bool,
    pub ring: bool,
    pub frames_acquired: u64,
    pub frames_pushed: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayDiagnostics {
    pub status: DisplayStatus,
    pub ccd_active: Option<bool>,
}

/// Active virtual monitor, expected timing, and expected HDR state.
pub type VirtualWarmState<'a> = (&'a Monitor, Timing, Option<bool>);

static PHYSICAL: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub struct Guard {
    pub output: String,
    pub(super) virtual_display: Option<VirtualDisplay>,
    physical_id: Option<String>,
    attached_existing: bool,
    generation: u64,
    hdr: Option<bool>,
}

impl Guard {
    #[allow(clippy::too_many_arguments)]
    pub fn new_virtual_options(
        output: &str,
        virtual_mode: bool,
        stable_id: &str,
        width: u32,
        height: u32,
        rate: Rate,
        hdr: Option<bool>,
        physical_resolution: Option<(u32, u32)>,
        physical_refresh: Option<Rate>,
        options: &VirtualOptions,
    ) -> Result<Self> {
        if hdr == Some(true) {
            bail!("HDR switching isn't available on macOS yet");
        }
        if virtual_mode {
            let (display, view, attached_existing) =
                VirtualDisplay::acquire(stable_id, (width, height, rate.0), options.clone())?;
            return Ok(Self {
                output: display.name.clone(),
                virtual_display: Some(display),
                physical_id: None,
                attached_existing,
                generation: view.generation,
                hdr,
            });
        }
        let monitor = modes::find(output)?;
        let current = modes::of(&monitor.info).context("the display has no mode")?;
        let current_timing = (
            current.dmPelsWidth,
            current.dmPelsHeight,
            current.refresh_mhz,
        );
        if physical_resolution.is_some() || physical_refresh.is_some() {
            let wanted = (
                physical_resolution.map_or(current_timing.0, |(w, _)| w),
                physical_resolution.map_or(current_timing.1, |(_, h)| h),
                physical_refresh.map_or(current_timing.2, |r| r.0),
            );
            if !timing_matches_exact(wanted, current_timing) {
                tracing::info!(output = %monitor.display_name, ?wanted, current = ?current_timing, "the physical display keeps its macOS mode");
            }
        }
        let id = monitor.device_id;
        lock(&PHYSICAL).push(id.clone());
        Ok(Self {
            output: monitor.display_name,
            virtual_display: None,
            physical_id: Some(id),
            attached_existing: false,
            generation: 0,
            hdr,
        })
    }

    pub fn switch_hdr(&mut self, requested: Option<bool>) -> Result<bool> {
        if self.hdr == requested || requested != Some(true) {
            self.hdr = requested;
            return Ok(true);
        }
        bail!("HDR switching isn't available on macOS yet")
    }

    pub fn rotate(&mut self, degrees: u16) -> Result<()> {
        let monitor = modes::find(&self.output)?;
        if monitor.info.rotation == degrees % 360 {
            return Ok(());
        }
        bail!("Display rotation changes aren't available on macOS yet")
    }

    pub fn scale(&mut self, configured: i64) -> Result<()> {
        if self.is_virtual() {
            let (w, h) = self
                .virtual_current_size()
                .context("the virtual display is gone")?;
            return modes::virtual_scale(&self.output, configured, w, h);
        }
        if configured == 0 {
            return Ok(());
        }
        bail!("Display scale changes aren't available on macOS yet")
    }

    pub fn apply_virtual_mode(&self, stage: &str) {
        if !self.attached_existing
            && let Some(display) = &self.virtual_display
            && let Err(error) = display.request(Owner::repair_mode)
        {
            tracing::warn!(output = %self.output, stage, %error, "the virtual display did not take its mode");
        }
    }

    pub fn is_virtual(&self) -> bool {
        self.virtual_display.is_some()
    }

    fn set_rate(&self, rate: Rate, lower: bool) -> Option<u32> {
        let display = self.virtual_display.as_ref()?;
        display.request(move |owner, key| owner.rate(key, rate.0, lower))
            .inspect_err(|error| tracing::warn!(output = %self.output, %error, "the virtual display keeps its refresh"))
            .ok()
    }

    pub fn raise_virtual_rate(&self, rate: Rate) -> Option<u32> {
        self.set_rate(rate, false)
    }

    pub fn retime_virtual_rate(&self, rate: Rate) -> Option<u32> {
        self.set_rate(rate, true)
    }

    pub fn virtual_current_mode(&self) -> Option<Timing> {
        self.virtual_display.as_ref()?.view().map(|view| view.mode)
    }

    pub fn reshape_virtual(&self, width: u32, height: u32) -> Result<()> {
        self.virtual_display
            .as_ref()
            .context("this stream has no virtual display")?
            .request(move |owner, key| owner.reshape(key, (width, height), false))
    }

    pub fn attached_existing(&self) -> bool {
        self.attached_existing
    }

    pub fn virtual_current_size(&self) -> Option<(u32, u32)> {
        self.virtual_current_mode().map(|mode| (mode.0, mode.1))
    }

    pub fn virtual_size(&self) -> Option<(u32, u32)> {
        let display = self.virtual_display.as_ref()?;
        let view = display.view()?;
        if self.attached_existing || view.users != 1 {
            return None;
        }
        let size = (view.mode.0, view.mode.1);
        let shown = modes::mode(&self.output).ok()?;
        ((shown.dmPelsWidth, shown.dmPelsHeight) == size).then_some(size)
    }

    // The owner publishes the new timing as part of reshape, including a reserved size change.
    pub fn adopt_virtual_size(&self, _width: u32, _height: u32) {}

    pub fn feed(&mut self) -> Result<bool> {
        let Some(display) = &mut self.virtual_display else {
            return Ok(false);
        };
        display.feed()?;
        let view = display.view().context("the virtual display is gone")?;
        if view.generation == self.generation {
            return Ok(false);
        }
        self.generation = view.generation;
        self.output.clone_from(&display.name);
        Ok(true)
    }

    pub fn diagnostics(&self, _stage: &str) -> Result<Option<DisplayDiagnostics>> {
        Ok(None)
    }

    pub fn monitor_status(&self) -> Option<DisplayStatus> {
        None
    }

    pub fn drain_display_log(&self) {}

    pub fn keep_alive(&mut self) -> Result<()> {
        Ok(())
    }

    pub fn resume(&mut self) -> Result<bool> {
        let recovered = self.feed()?;
        self.apply_virtual_mode("resume");
        Ok(recovered)
    }

    pub fn virtual_warm_state<'a>(&self, monitors: &'a [Monitor]) -> Option<VirtualWarmState<'a>> {
        let display = self.virtual_display.as_ref()?;
        let view = display.view()?;
        if view.generation != self.generation {
            return None;
        }
        let monitor = monitors
            .iter()
            .find(|m| m.display_name == self.output && m.is_rubylight())?;
        Some((monitor, view.mode, self.hdr))
    }

    pub(super) fn owns(&self, monitor: &Monitor) -> bool {
        self.virtual_display
            .as_ref()
            .is_some_and(|display| monitor.device_id == display.device_id())
    }

    pub(super) fn generation(&self) -> u64 {
        self.generation
    }

    pub fn renew_virtual(&mut self) -> Result<()> {
        Ok(())
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(id) = &self.physical_id {
            let mut held = lock(&PHYSICAL);
            if let Some(index) = held.iter().position(|held| held == id) {
                held.swap_remove(index);
            }
        }
    }
}

/// The displays that are on.
pub fn baseline_nodes() -> Result<Vec<Node>> {
    Ok(super::monitors()?.iter().map(node_of).collect())
}

/// Device ids held by a stream, a paused game or a retained remote monitor.
pub fn leased_displays() -> Vec<String> {
    let mut held = lock(&PHYSICAL).clone();
    held.extend(virtual_display::leased_virtual_displays());
    held.sort_unstable();
    held.dedup();
    held
}

/// The rotation in degrees and the pixel size of the display a stream on `output` gets.
pub fn stream_display_rotation(output: &str) -> Result<(u16, (u32, u32))> {
    let monitors = Topology::query()?.monitors();
    let chosen = if output.is_empty() {
        monitors.iter().find(|m| m.primary).or(monitors.first())
    } else {
        monitors.iter().find(|m| m.matches(output))
    }
    .context("display unavailable")?;
    let mode = modes::of(&chosen.info).context("the display has no mode")?;
    Ok((chosen.info.rotation, (mode.dmPelsWidth, mode.dmPelsHeight)))
}
