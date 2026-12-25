//! KWin's displays: straight through its output protocol on Wayland, and through
//! `kscreen-doctor` on X11.
mod direct;
mod doctor;
mod protocol;

use crate::heads::{Change, Head, Mode};
use anyhow::Result;

pub(crate) fn available() -> bool {
    direct::available() || doctor::available()
}
pub(crate) fn heads() -> Result<Vec<Head>> {
    if direct::available() {
        direct::heads()
    } else {
        doctor::heads()
    }
}
pub(crate) fn apply(changes: &[Change]) -> Result<()> {
    if direct::available() {
        direct::apply(changes)
    } else {
        doctor::apply(changes)
    }
}
/// Whether KWin is new enough to give its virtual displays another mode than the one they are
/// made with.
pub fn takes_modes() -> bool {
    direct::takes_modes()
}
/// Gives a virtual display of KWin's a mode it does not list.
pub(crate) fn add_mode(name: &str, mode: Mode) -> Result<()> {
    anyhow::ensure!(
        direct::takes_modes(),
        "this version of KWin takes no modes of other programs"
    );
    direct::add_mode(name, mode)
}
