//! Routing sound from individual programs requires a native audio backend.
use anyhow::{Result, bail};
use butterpollo_config::config::Config;
use std::path::Path;

#[derive(Debug, Default, PartialEq)]
pub struct OnThePc {
    /// Processes of the game whose sound does.
    pub pids: Vec<u32>,
    /// Whether what plays there may be voice chat only.
    pub maybe_voice: bool,
}

/// The process hasn't opened its sound yet: try again once it has ([`no_sound_yet`]).
#[derive(Debug)]
pub struct NoSoundYet;
impl std::fmt::Display for NoSoundYet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the game has not opened its sound yet")
    }
}
impl std::error::Error for NoSoundYet {}
/// Whether `error` is [`NoSoundYet`]: the route is tried again later.
pub fn no_sound_yet(error: &anyhow::Error) -> bool {
    error.is::<NoSoundYet>()
}

/// A program with a playback stream open on a device ([`players_on`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Player {
    pub pid: u32,
    pub sounding: bool,
}

pub fn players_on(_sink: &str) -> Result<Vec<Player>> {
    bail!("Application sound enumeration isn't available on macOS yet")
}
pub struct AppRoute(std::convert::Infallible);
impl AppRoute {
    pub fn acquire(_config: &Config, _directory: &Path, _pid: u32) -> Result<Self> {
        bail!("Application sound routing isn't available on macOS yet")
    }
    pub fn follow(
        _route: &mut Option<Self>,
        _config: &Config,
        _directory: &Path,
        _process: Option<&crate::process::AudioProcess>,
    ) -> Result<()> {
        bail!("Application sound routing isn't available on macOS yet")
    }
    pub fn program(&self) -> &str {
        match self.0 {}
    }
    pub fn users_device(&self) -> Option<&str> {
        match self.0 {}
    }
    pub fn plays_elsewhere(_routes: &[&AppRoute], _unrouted: &[u32]) -> Result<OnThePc> {
        bail!("Application sound routing isn't available on macOS yet")
    }
}
pub struct Closing(std::convert::Infallible);
// Its owner ends it by dropping it, as on the other systems.
impl Drop for Closing {
    fn drop(&mut self) {
        match self.0 {}
    }
}
pub fn put_back(_directory: &Path, _pids: impl FnOnce() -> Result<Vec<u32>>) -> Result<Closing> {
    bail!("Application sound routing isn't available on macOS yet")
}
pub fn recover(_directory: &Path) -> Result<()> {
    // No route can have been installed by this backend.
    Ok(())
}
