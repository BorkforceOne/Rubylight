//! Keeps a game's windows on the stream's display. A Wayland compositor places windows itself:
//! the display layout makes the stream's display the primary (or only) one, which is where new
//! windows open, and gamescope is a display of its own.
use butterpollo_session::background::Rect;
use std::collections::BTreeSet;

#[derive(Default)]
pub struct Keeper {}
/// What one pass did.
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
    pub fn pass(&mut self, processes: &BTreeSet<u32>, target: Rect) -> Pass {
        use rubylight_linux_desktop::{gamescope, windows};
        let mut pass = Pass::default();
        if processes.is_empty() || gamescope::reserved() {
            return pass;
        }
        // A compositor controls placement and focus. Report windows still outside
        // the intended display without imposing any focus change on the PC user.
        for window in windows::windows() {
            if window.minimized || !processes.contains(&window.pid) {
                continue;
            }
            pass.windows += 1;
            let rect = window.rect;
            let x = rect.left.midpoint(rect.right);
            let y = rect.top.midpoint(rect.bottom);
            if !(target.x..target.x.saturating_add(target.width)).contains(&x)
                || !(target.y..target.y.saturating_add(target.height)).contains(&y)
            {
                pass.pending += 1;
            }
        }
        pass
    }
}
pub fn fake_focus(_window: isize, _processes: &BTreeSet<u32>, _target: Rect) {}
