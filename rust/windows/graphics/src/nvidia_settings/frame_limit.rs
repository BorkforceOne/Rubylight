//! The frame limit a stream sets where RTSS can't, and how it goes back without the host that
//! set it.
use super::{JOURNAL_FILE, NvidiaBackend};
use crate::radeon::{Controller, Journal, RadeonBackend, Scope, owner::Owner};
use anyhow::{Context, Result, bail};
use std::{path::Path, sync::mpsc, time::Duration};

/// "Max Frame Rate" of the NVIDIA Control Panel.
pub const FRAME_LIMIT: &str = "nvidia_frame_rate_limit.fps";
/// The journal's session id of a stream's frame limit; no device has it.
pub const FRAME_LIMIT_SESSION: &str = "stream-frame-limit";

/// Puts back the frame limit a host that is gone left in the driver: for the crash watcher, and for
/// the start of a host that controls another GPU maker's driver. Other settings in the journal are
/// the host's worker's to put back. The limit of a host that runs, this one or another, stays.
///
/// It calls the NVIDIA driver, which may be what brought the host down and may never answer:
/// nothing the user waits for may wait for this ([`within`]).
pub fn recover_frame_limit(directory: &Path) -> Result<()> {
    let path = directory.join(JOURNAL_FILE);
    let journal = Journal::load(&path)?;
    let left = journal
        .entries
        .iter()
        .any(|entry| entry.session == FRAME_LIMIT_SESSION);
    let runs = |owner: Owner| {
        Ok::<_, anyhow::Error>(owner == Owner::current()? || owner.is_other_and_alive())
    };
    if !left || journal.owner.map(runs).transpose()?.unwrap_or(false) {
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

/// Does `work` on a thread of its own and waits at most `wait` for it. One that takes longer is
/// left alone; what it could not put back stays journaled for the next host's start.
pub fn within(wait: Duration, work: impl FnOnce() -> Result<()> + Send + 'static) -> Result<()> {
    let (done, answer) = mpsc::channel();
    std::thread::Builder::new()
        .name("frame-limit-recovery".into())
        .spawn(move || {
            let _ = done.send(work());
        })
        .context("starting the thread for the NVIDIA driver's frame limit")?;
    answer.recv_timeout(wait).unwrap_or_else(|_| {
        bail!(
            "the NVIDIA driver did not answer within {} ms; the user's frame limit stays journaled for the next start",
            wait.as_millis()
        )
    })
}

pub(super) fn put_back(backend: impl RadeonBackend, journal: &Path) -> Result<()> {
    let mut controller = Controller::new(backend, journal.to_path_buf()).with_machine_scope(true);
    let report = controller.restore(Scope::Session(FRAME_LIMIT_SESSION))?;
    if !report.is_clean() {
        bail!("the NVIDIA driver did not take the user's frame limit back; it stays journaled");
    }
    Ok(())
}
