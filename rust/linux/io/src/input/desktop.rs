//! Windows' secure desktops have no counterpart: a lock screen is a surface of the same
//! compositor, and virtual devices reach it like real ones.

pub fn follow_input_desktop() -> bool {
    false
}
pub fn input_desktop_name() -> Option<String> {
    Some("Default".into())
}
/// A lock screen does not switch the input desktop. Session locking is queried separately.
pub fn secure_desktop_shown() -> bool {
    false
}
pub fn desktop_refused(_error: &anyhow::Error) -> bool {
    false
}
pub fn keep_on_input_desktop() {}
pub fn on_input_desktop<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    work()
}

/// Linux has neither Windows' lock curtain nor an Xbox filter tied to a DWM process.
pub fn raise_sign_in_before_plug() {}
pub fn ensure_live_dwm() {}

use butterpollo_session::workstation::game::{
    pad::{Maker, PrivatePad},
    refusal::Refusal,
};

/// An ordinary uinput pad cannot guarantee the isolation of a Work session.
pub struct PrivatePads;
impl PrivatePads {
    pub fn lately() -> bool {
        false
    }
}
impl Maker for PrivatePads {
    fn available(&self) -> Result<(), Refusal> {
        Err(Refusal::NoPrivatePad)
    }
    fn plug(&mut self, _session: u32) -> Result<Box<dyn PrivatePad>, Refusal> {
        Err(Refusal::NoPrivatePad)
    }
}
