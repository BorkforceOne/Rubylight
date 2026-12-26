//! Modes, scales and HDR of one display.
#![allow(non_snake_case)] // The host reads a mode by the names Windows gives its fields.

use super::{Monitor, Timing, Topology};
use crate::cg::{self, DisplayInfo};
use anyhow::{Context, Result, bail};
use butterpollo_media_policy::{
    display_policy::{DISPLAY_SCALES, refresh_matches, refresh_matches_exact},
    framegen::Rate,
};

/// A display's mode as its picture is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayMode {
    pub dmPelsWidth: u32,
    pub dmPelsHeight: u32,
    /// Whole hertz.
    pub dmDisplayFrequency: u32,
    pub refresh_mhz: u32,
}

pub(super) fn of(info: &DisplayInfo) -> Option<DisplayMode> {
    if info.pixel_width == 0 || info.pixel_height == 0 {
        return None;
    }
    Some(DisplayMode {
        dmPelsWidth: info.pixel_width,
        dmPelsHeight: info.pixel_height,
        dmDisplayFrequency: (info.refresh_mhz + 500) / 1000,
        refresh_mhz: info.refresh_mhz,
    })
}

pub(super) fn percent(scale: f64) -> u32 {
    (scale * 100.0).round().clamp(1.0, 1000.0) as u32
}

/// Resolves a live display by its output name or stable device id.
pub fn find(output: &str) -> Result<Monitor> {
    let monitors = Topology::query()?.monitors();
    if output.is_empty() {
        return monitors
            .iter()
            .find(|m| m.primary)
            .or_else(|| monitors.first())
            .cloned()
            .context("no display is available");
    }
    monitors
        .into_iter()
        .find(|monitor| monitor.matches(output))
        .with_context(|| format!("the display {output} is not on"))
}

pub fn mode(name: &str) -> Result<DisplayMode> {
    let monitor = find(name)?;
    of(&monitor.info).with_context(|| format!("the display {name} has no mode"))
}

pub fn set_mode(name: &str, width: u32, height: u32, fps: u32) -> Result<()> {
    let monitor = find(name)?;
    let timing = (
        width,
        height,
        fps.checked_mul(1000).context("refresh overflow")?,
    );
    if monitor.is_rubylight() {
        return super::virtual_display::set_mode(&monitor.device_id, timing);
    }
    let current = of(&monitor.info).context("the display has no mode")?;
    if timing_matches_exact(
        timing,
        (
            current.dmPelsWidth,
            current.dmPelsHeight,
            current.refresh_mhz,
        ),
    ) {
        return Ok(());
    }
    bail!("Physical display mode changes are unavailable on macOS")
}

/// Strict, symmetric timing check.
pub fn timing_matches_exact(expected: Timing, actual: Timing) -> bool {
    (expected.0, expected.1) == (actual.0, actual.1) && refresh_matches_exact(expected.2, actual.2)
}

/// Whether a display shows a mode: same size, the exact refresh for explicit fractional
/// requests and the nominal one for whole ones.
pub fn timing_matches(requested: Timing, actual: Timing) -> bool {
    (requested.0, requested.1) == (actual.0, actual.1) && refresh_matches(requested.2, actual.2)
}

pub fn highest_refresh(output: &str, resolution: Option<(u32, u32)>) -> Result<Rate> {
    let monitor = find(output)?;
    let current = of(&monitor.info).context("the display has no mode")?;
    let all = cg::display_modes(monitor.info.id);
    let target = resolution
        .filter(|&(w, h)| {
            all.iter()
                .any(|m| (m.pixel_width, m.pixel_height) == (w, h))
        })
        .unwrap_or((current.dmPelsWidth, current.dmPelsHeight));
    let best = all
        .iter()
        .filter(|m| (m.pixel_width, m.pixel_height) == target)
        .map(|m| m.refresh_mhz)
        .max()
        .filter(|&rate| rate > 0)
        .unwrap_or(current.refresh_mhz);
    Ok(Rate(best))
}

/// The display's backing scale in percent.
pub fn dpi_scale(monitor: &Monitor) -> Result<u32> {
    Ok(percent(find(&monitor.display_name)?.info.scale))
}

pub fn set_dpi_scale(_monitor: &Monitor, _percent: u32) -> Result<()> {
    bail!("Display scale changes aren't available on macOS yet")
}

/// The largest scale, in percent, that leaves the display a desktop of at least 640 by 360.
pub fn largest_scale(output: &str) -> Result<u32> {
    let mode = mode(output)?;
    let most = (mode.dmPelsWidth * 100 / 640).min(mode.dmPelsHeight * 100 / 360);
    let fitting = DISPLAY_SCALES.iter().rfind(|scale| **scale <= most);
    Ok(fitting.copied().unwrap_or(100))
}

pub fn output_scale(output: &str) -> Result<u32> {
    Ok(percent(find(output)?.info.scale))
}

pub fn virtual_scale(_output: &str, configured: i64, _width: u32, _height: u32) -> Result<()> {
    if matches!(configured, 0 | 100) {
        return Ok(());
    }
    bail!("Display scale changes aren't available on macOS yet")
}

/// The percent `dd_virtual_display_scale` asks of a display of this size: the value itself, or
/// for a negative one the scale nearest to what Windows recommends for it.
pub fn scale_percent(configured: i64, width: u32, height: u32) -> Result<u32> {
    if configured >= 0 {
        return Ok(u32::try_from(configured)?);
    }
    let ideal = f64::from(width.min(height)) * 100.0 / 864.0;
    let distance = |scale: u32| (f64::from(scale) - ideal).abs();
    Ok(DISPLAY_SCALES
        .into_iter()
        .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
        .unwrap_or(100))
}

pub fn set_hdr(monitor: &Monitor, enabled: bool) -> Result<()> {
    if !enabled && !monitor.hdr_enabled {
        return Ok(());
    }
    bail!("HDR switching isn't available on macOS yet")
}

/// SDR white on an HDR display. HDR switching isn't available on macOS yet.
pub fn sdr_white_nits(_output: &str) -> Option<f32> {
    None
}
