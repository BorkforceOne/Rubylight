//! Lossless Scaling is a Windows program that draws over a game's window. It is never found here,
//! and the console says so.
use std::{collections::BTreeSet, path::PathBuf};

pub const PROCESSES: [&str; 2] = ["LosslessScaling.exe", "Lossless Scaling.exe"];
pub fn scoring_environment() -> (u32, Option<String>) {
    (
        std::thread::available_parallelism().map_or(1, |n| n.get() as u32),
        None,
    )
}
pub fn in_front(_pid: u32) -> bool {
    false
}
pub fn program(_configured: &str) -> Option<PathBuf> {
    None
}
pub fn settings_path() -> Option<PathBuf> {
    None
}
pub fn windows_of(_pid: u32) -> Vec<isize> {
    vec![]
}
pub fn minimize(_pid: u32) {}
pub fn minimized_windows() -> BTreeSet<isize> {
    BTreeSet::new()
}
/// macOS moves windows off a display that goes and minimises none.
pub fn restore_minimized(_pid: u32, _before: &BTreeSet<isize>) -> bool {
    false
}
/// Bringing another program to the front isn't available on macOS yet.
pub fn focus(_pid: u32) -> bool {
    false
}
pub fn focus_quietly(_pid: u32) -> bool {
    false
}
pub fn press(_modifiers: &[u16], _code: u16) -> bool {
    false
}
