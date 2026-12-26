//! Application window capture isn't available on macOS yet; avoids Screen Recording queries.

use anyhow::{Result, bail};
use butterpollo_media_policy::app_window::Candidate;
pub use butterpollo_media_policy::app_window::WindowTarget;

/// Desktop rectangle in logical coordinates, matching the fields of Windows/Linux `RECT`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

pub fn check_window(_target: &WindowTarget) -> Result<()> {
    bail!("Window capture isn't available on macOS yet")
}

pub fn app_windows_complete() -> bool {
    false
}

pub fn app_windows() -> Result<Vec<Candidate>> {
    Ok(Vec::new())
}

pub fn foreground_window() -> Option<u64> {
    None
}

pub fn app_window_target(_id: u64, _pid: u32, _client: bool) -> Result<String> {
    bail!("Window capture isn't available on macOS yet")
}

pub fn window_target_rect(_name: &str) -> Option<WindowRect> {
    None
}
