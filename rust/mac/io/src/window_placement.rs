//! No windows are discovered, moved or focused on macOS.
use butterpollo_session::background::Rect;
use std::collections::BTreeSet;
#[derive(Default)]
pub struct Keeper {}
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pass {
    pub windows: usize,
    pub moved: usize,
    pub pending: usize,
    pub given_up: usize,
    pub main: Option<(isize, u32)>,
    pub released_clip: bool,
}
impl Keeper {
    pub fn pass(&mut self, _processes: &BTreeSet<u32>, _target: Rect) -> Pass {
        Pass::default()
    }
}
pub fn fake_focus(_window: isize, _processes: &BTreeSet<u32>, _target: Rect) {}
