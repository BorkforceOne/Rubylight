//! The end of the login session or the PC.
use anyhow::{Result, bail};

/// How the session ends, for the log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ending {
    pub logoff: bool,
    pub critical: bool,
    pub close_app: bool,
}

/// macOS tells only programs with a window in advance. The host gets `SIGTERM` like every other
/// program, which [`crate::process::StopSignal`] answers with an orderly shutdown.
pub struct SessionEndWatch(std::convert::Infallible);
// Its owner ends it by dropping it, as on the other systems.
impl Drop for SessionEndWatch {
    fn drop(&mut self) {
        match self.0 {}
    }
}
impl SessionEndWatch {
    pub fn start(_on_end: impl FnOnce(Ending) + Send + 'static) -> Result<Self> {
        bail!("macOS announces a logout or shutdown to the host only by ending it")
    }
}
