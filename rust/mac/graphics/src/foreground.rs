//! Foreground window discovery isn't available on macOS yet; avoids Screen Recording and
//! Accessibility queries. Display rectangles use read-only CoreGraphics bounds.

use crate::capture::{Display, display_rect as capture_rect};
use butterpollo_media_policy::capture_policy::InFront;

#[derive(Default)]
pub struct Tracker(());

impl Tracker {
    pub fn poll(&self, _owned: &[u32], _display: &Display) -> Option<String> {
        None
    }

    pub fn poll_process(&self, _owned: &[u32], _display: &Display) -> Option<(String, u32)> {
        None
    }
}

pub fn process() -> Option<u32> {
    None
}

pub fn active_process() -> Option<u32> {
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForegroundWindow {
    pub pid: u32,
    /// `[left, top, right, bottom]` in the desktop's logical coordinates.
    pub window_rect: [i32; 4],
    pub window_monitor_rect: Option<[i32; 4]>,
    pub exclusive_fullscreen: bool,
}

pub fn active_window() -> Option<ForegroundWindow> {
    None
}

/// Desktop rectangle of `display`, or the primary display when `display` is empty.
pub fn display_rect(display: &str) -> Option<[i32; 4]> {
    capture_rect(display)
}

pub fn in_front(_display: &str) -> InFront {
    InFront::Nothing
}

pub fn exclusive_fullscreen() -> bool {
    false
}
