//! Where each connected display sits on the desktop, for the console's read-only display map.

use super::Monitor;
use serde::Serialize;

/// A display's place on the desktop, in its logical coordinates, and its mode.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Geometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub refresh: f64,
    /// In percent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<u32>,
}

/// A display with its place on the desktop, as `/api/display-devices` lists it.
#[derive(Serialize)]
pub struct Placed<'a> {
    #[serde(flatten)]
    pub monitor: &'a Monitor,
    #[serde(flatten)]
    pub geometry: Option<Geometry>,
    #[serde(rename = "virtual")]
    pub is_virtual: bool,
}

/// The display's current place and mode, or `None` for one without a valid pixel size.
pub fn geometry(monitor: &Monitor) -> Option<Geometry> {
    let mode = super::modes::of(&monitor.info)?;
    Some(Geometry {
        x: monitor.info.x,
        y: monitor.info.y,
        width: mode.dmPelsWidth,
        height: mode.dmPelsHeight,
        refresh: f64::from(mode.refresh_mhz) / 1000.0,
        scale: Some(super::modes::percent(monitor.info.scale)),
    })
}

/// Every display with its place on the desktop.
pub fn placed(monitors: &[Monitor]) -> Vec<Placed<'_>> {
    monitors
        .iter()
        .map(|monitor| Placed {
            monitor,
            geometry: geometry(monitor),
            is_virtual: monitor.is_rubylight(),
        })
        .collect()
}
