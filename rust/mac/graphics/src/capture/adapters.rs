//! Live displays (from `rubylight-mac-display` / CoreGraphics) and GPU inventory (from `host_diag`).

use anyhow::{Context, Result, bail};
use butterpollo_config::config::Config;
use butterpollo_media_policy::encoder_gpu;
use serde::Serialize;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Display {
    pub device_id: String,
    pub display_name: String,
    pub friendly_name: String,
    /// Pixel dimensions of the current display mode.
    pub width: u32,
    pub height: u32,
    /// Top-left position on the desktop in logical coordinates.
    pub x: i32,
    pub y: i32,
    pub primary: bool,
    pub adapter: String,
    #[serde(skip)]
    pub adapter_index: u32,
    #[serde(skip)]
    pub output_index: u32,
}

pub fn displays() -> Result<Vec<Display>> {
    Ok(describe(&rubylight_mac_display::display::monitors()?))
}

pub(super) fn describe(monitors: &[rubylight_mac_display::display::Monitor]) -> Vec<Display> {
    let gpus = gpus().unwrap_or_default();
    let adapter = gpus.first().map(|g| g.name.clone()).unwrap_or_default();
    let adapter_index = if gpus.is_empty() { u32::MAX } else { 0 };
    monitors
        .iter()
        .enumerate()
        .map(|(index, monitor)| {
            let (width, height) = monitor.pixel_size();
            let (x, y) = monitor.position();
            Display {
                device_id: monitor.device_id.clone(),
                display_name: monitor.display_name.clone(),
                friendly_name: monitor.friendly_name.clone(),
                width,
                height,
                x,
                y,
                primary: monitor.primary,
                adapter: adapter.clone(),
                adapter_index,
                output_index: index as u32,
            }
        })
        .collect()
}

pub(super) fn select_display<'a>(
    choices: &'a [Display],
    name: &str,
) -> Result<Option<&'a Display>> {
    if name.is_empty() {
        return Ok(choices.iter().find(|d| d.primary).or(choices.first()));
    }
    choices
        .iter()
        .find(|d| {
            d.display_name.eq_ignore_ascii_case(name) || d.device_id.eq_ignore_ascii_case(name)
        })
        .map(Some)
        .with_context(|| format!("selected capture display is unavailable: {name}"))
}

pub fn display_present(name: &str) -> bool {
    name == super::WAITING_WINDOW
        || name.starts_with(butterpollo_media_policy::app_window::WINDOW_TARGET_PREFIX)
        || displays().is_ok_and(|choices| select_display(&choices, name).is_ok_and(|d| d.is_some()))
}

/// The display's rectangle on the desktop as `[left, top, right, bottom]` in logical coordinates.
pub(crate) fn display_rect(name: &str) -> Option<[i32; 4]> {
    let monitors = rubylight_mac_display::display::monitors().ok()?;
    let monitor = if name.is_empty() {
        monitors.iter().find(|m| m.primary).or(monitors.first())?
    } else {
        monitors.iter().find(|m| m.matches(name))?
    };
    let (x, y) = monitor.position();
    let (w, h) = monitor.logical_size();
    Some([x, y, x.saturating_add(w as i32), y.saturating_add(h as i32)])
}

pub fn primary_display() -> Option<String> {
    let choices = displays().ok()?;
    let display = select_display(&choices, "").ok()??;
    Some(display.display_name.clone())
}

pub fn published_refresh_hz(name: &str) -> Option<u32> {
    let monitors = rubylight_mac_display::display::monitors().ok()?;
    let monitor = if name.is_empty() {
        monitors.iter().find(|m| m.primary).or(monitors.first())?
    } else {
        monitors.iter().find(|m| m.matches(name))?
    };
    let mhz = monitor.refresh_mhz();
    (mhz > 0).then(|| (mhz + 500) / 1000)
}

#[derive(Clone, Debug, Serialize)]
pub struct Gpu {
    pub name: String,
    pub vendor: u32,
    pub dedicated_memory: u64,
    #[serde(skip)]
    pub device: u32,
    pub luid: (u32, i32),
    pub pnp_id: Option<String>,
    #[serde(skip)]
    pub preference: Option<(u32, u32)>,
}

pub fn gpus() -> Result<Vec<Gpu>> {
    let model = crate::host_diag::model().unwrap_or_else(|| "GPU0".to_owned());
    Ok(crate::host_diag::gpus()
        .into_iter()
        .enumerate()
        .map(|(index, gpu)| Gpu {
            name: gpu.name,
            vendor: gpu.vendor,
            dedicated_memory: gpu.memory_bytes,
            device: gpu.device,
            luid: ((index + 1) as u32, 0),
            pnp_id: Some(format!("APPLE\\{model}")),
            preference: None,
        })
        .collect())
}

pub fn gpu_adapters(gpus: &[Gpu]) -> Vec<encoder_gpu::Adapter> {
    gpus.iter()
        .map(|gpu| encoder_gpu::Adapter {
            name: gpu.name.clone(),
            vendor: gpu.vendor,
        })
        .collect()
}

/// The GPU named by the Graphics card setting; `None` on Automatic.
pub fn select_gpu<'a>(
    gpus: &'a [Gpu],
    adapter_name: &str,
    pnp_id: &str,
) -> Result<Option<&'a Gpu>> {
    if adapter_name.is_empty() && pnp_id.is_empty() {
        return Ok(None);
    }
    let mut matches = gpus.iter().filter(|gpu| {
        if pnp_id.is_empty() {
            gpu.name == adapter_name
        } else {
            gpu.pnp_id
                .as_deref()
                .is_some_and(|id| id.eq_ignore_ascii_case(pnp_id))
        }
    });
    let gpu = matches.next();
    if gpu.is_none() || (!pnp_id.is_empty() && matches.next().is_some()) {
        bail!("configured GPU adapter was not resolved uniquely: {adapter_name} {pnp_id}");
    }
    Ok(gpu)
}

pub fn automatic_switch() -> Option<String> {
    None
}

fn choice<'a>(gpus: &'a [Gpu], adapter_name: &str, pnp_id: &str) -> Result<Option<&'a Gpu>> {
    if let Some(gpu) = select_gpu(gpus, adapter_name, pnp_id)? {
        return Ok(Some(gpu));
    }
    Ok(gpus.first())
}

pub(super) fn stream_choice(adapter_name: &str, pnp_id: &str) -> Result<Option<Gpu>> {
    let gpus = gpus()?;
    Ok(choice(&gpus, adapter_name, pnp_id)
        .map_err(|_| anyhow::anyhow!(missing_gpu_text(adapter_name, pnp_id)))?
        .cloned())
}

pub fn stream_adapter(
    _display: Option<&str>,
    adapter_name: &str,
    pnp_id: &str,
) -> (String, String) {
    (adapter_name.to_owned(), pnp_id.to_owned())
}

pub fn stream_gpu(
    _display: &str,
    adapter_name: &str,
    pnp_id: &str,
) -> Result<(String, (u32, i32))> {
    stream_choice(adapter_name, pnp_id)?
        .map(|gpu| (gpu.name, gpu.luid))
        .context("no GPU was detected on this Mac")
}

pub fn stream_gpu_vendor(config: &Config) -> Option<u32> {
    stream_choice(
        config.get("adapter_name", ""),
        config.get("adapter_pnp_id", ""),
    )
    .ok()?
    .map(|gpu| gpu.vendor)
}

pub fn missing_gpu_text(adapter_name: &str, pnp_id: &str) -> String {
    let named = if adapter_name.is_empty() {
        pnp_id
    } else {
        adapter_name
    };
    format!(
        "The GPU chosen under Graphics card ({named}) is not available: no such GPU is present now. Rubylight does not switch to another GPU on its own: reconnect it, or choose another GPU or Automatic under Graphics card, then reconnect."
    )
}

pub fn render_gpu<'a>(
    gpus: &'a [Gpu],
    adapter_name: &str,
    pnp_id: &str,
) -> Result<Option<&'a Gpu>> {
    select_gpu(gpus, adapter_name, pnp_id)
        .map_err(|_| anyhow::anyhow!(missing_gpu_text(adapter_name, pnp_id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpus_and_displays_enumerate_on_macos() {
        let gpus = gpus().expect("GPU enumeration should succeed");
        assert!(!gpus.is_empty(), "Mac should report its GPU");
        assert!(!gpus[0].name.is_empty());
        let displays = displays().expect("display enumeration should succeed");
        if let Some(first) = displays.first() {
            assert!(display_present(&first.display_name));
            assert!(display_rect(&first.display_name).is_some());
            assert!(primary_display().is_some());
        }
    }
}
