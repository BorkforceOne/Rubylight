//! Display recovery on macOS.
//!
//! Virtual displays belong to WindowServer and temporary main-display changes revert on exit.
//! An unplug queued while the output is asleep is processed at the next wake. Only the sound output
//! a stream muted outlives the host; its own journal says which (`audio_route` in the I/O crate).

use anyhow::Result;
use butterpollo_media_policy::topology::Position;
use std::path::Path;

#[derive(Clone, Copy)]
pub struct RecoveryHooks {
    pub limiter: fn(&Path) -> Result<()>,
    pub audio: fn(&Path) -> Result<()>,
    pub microphone: fn(&Path) -> Result<()>,
}

/// Puts back what an earlier host left; what fails is answered, and tried again later.
pub fn initialize_with(directory: &Path, hooks: RecoveryHooks) -> Result<Option<anyhow::Error>> {
    Ok((hooks.audio)(directory).err())
}

pub fn has_pending() -> bool {
    false
}

pub fn recover_pending() -> Result<bool> {
    Ok(false)
}

pub fn wait_and_recover_with(_pid: u32, _directory: &Path, _hooks: RecoveryHooks) -> Result<()> {
    Ok(())
}

pub fn reset() -> Result<()> {
    Ok(())
}

pub fn release(_id: &str) -> Result<()> {
    Ok(())
}

pub fn position(_id: &str, _output: &str, _before: Position, _applied: Position) -> Result<()> {
    Ok(())
}

pub fn release_position(_id: &str) -> Result<()> {
    Ok(())
}

pub fn external(_pending: bool) -> Result<()> {
    Ok(())
}

pub fn audio(_pending: bool) -> Result<()> {
    Ok(())
}

pub fn microphone(_pending: bool) -> Result<()> {
    Ok(())
}
