//! The frame limit a stream sets where RTSS can't, and how it goes back without the host that
//! set it.
use super::{JOURNAL_FILE, NvidiaBackend};
use crate::radeon::{Controller, Journal, RadeonBackend, Scope, owner::Owner};
use anyhow::{Result, bail};
use std::path::Path;

/// "Max Frame Rate" of the NVIDIA Control Panel.
pub const FRAME_LIMIT: &str = "nvidia_frame_rate_limit.fps";
/// The journal's session id of a stream's frame limit; no device has it.
pub const FRAME_LIMIT_SESSION: &str = "stream-frame-limit";

/// Puts back the frame limit a host that is gone left in the driver: for the crash watcher and
/// the next host's start, whichever GPU maker's driver that host then controls. Other settings in
/// the journal are the host's worker's to put back. A limit this very process set is live, and
/// stays.
pub fn recover_frame_limit(directory: &Path) -> Result<()> {
    let path = directory.join(JOURNAL_FILE);
    let journal = Journal::load(&path)?;
    let left = journal
        .entries
        .iter()
        .any(|entry| entry.session == FRAME_LIMIT_SESSION);
    if !left || journal.owner == Some(Owner::current()?) {
        return Ok(());
    }
    if crate::nvidia_profile::NvApi::open()?.is_none() {
        // The card or its driver was removed. The journal keeps the value for the worker, should
        // it come back; until then nothing limits games.
        tracing::info!("this PC has no NVIDIA driver any more; its frame limit stays journaled");
        return Ok(());
    }
    put_back(NvidiaBackend, &path)
}

pub(super) fn put_back(backend: impl RadeonBackend, journal: &Path) -> Result<()> {
    let mut controller = Controller::new(backend, journal.to_path_buf()).with_machine_scope(true);
    let report = controller.restore(Scope::Session(FRAME_LIMIT_SESSION))?;
    if !report.is_clean() {
        bail!("the NVIDIA driver did not take the user's frame limit back; it stays journaled");
    }
    Ok(())
}
