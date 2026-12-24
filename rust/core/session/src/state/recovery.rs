//! Record pending audio, microphone and frame limiter changes in the host's
//! recovery journal. The platform I/O backend never owns the display journal.
use anyhow::Result;
use std::sync::OnceLock;

#[derive(Clone, Copy)]
pub struct Journal {
    pub audio: fn(bool) -> Result<()>,
    pub microphone: fn(bool) -> Result<()>,
    pub external: fn(bool) -> Result<()>,
}

static JOURNAL: OnceLock<Journal> = OnceLock::new();

pub fn set_journal(journal: Journal) {
    let _ = JOURNAL.set(journal);
}

pub fn mark_audio(pending: bool) -> Result<()> {
    JOURNAL.get().map_or(Ok(()), |hooks| (hooks.audio)(pending))
}

pub fn mark_microphone(pending: bool) -> Result<()> {
    JOURNAL
        .get()
        .map_or(Ok(()), |hooks| (hooks.microphone)(pending))
}

pub fn mark_external(pending: bool) -> Result<()> {
    JOURNAL
        .get()
        .map_or(Ok(()), |hooks| (hooks.external)(pending))
}
