//! Display recovery on macOS.
//!
//! Virtual displays belong to WindowServer and temporary main-display changes revert on exit.
//! An unplug queued while the output is asleep is processed at the next wake.

use anyhow::Result;
use butterpollo_media_policy::topology::Position;
use std::path::Path;

#[derive(Clone, Copy)]
pub struct RecoveryHooks {
    pub limiter: fn(&Path) -> Result<()>,
    pub audio: fn(&Path) -> Result<()>,
    pub microphone: fn(&Path) -> Result<()>,
}

/// WindowServer handles recovery of process-owned display changes.
pub fn initialize_with(_directory: &Path, _hooks: RecoveryHooks) -> Result<Option<anyhow::Error>> {
    Ok(None)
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
