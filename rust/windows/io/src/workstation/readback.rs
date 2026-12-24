//! Bound the time between full route checks, even with frequent input.
use anyhow::Result;
use std::cell::Cell;
use std::time::{Duration, Instant};

// Notifications are sticky, including changes reverted between calls. In
// addition to those checks, read back the actual settings during a burst.
// Neither a packet nor an identity check can extend the readback interval.
const ROUTE_READBACK: Duration = Duration::from_millis(100);

pub(super) fn readback_due(last: Option<Instant>, now: Instant) -> bool {
    last.and_then(|at| now.checked_duration_since(at))
        .is_none_or(|age| age >= ROUTE_READBACK)
}

/// One such readback, shared by everything on its thread that depends on the same settings.
#[derive(Default)]
pub struct Readback(Cell<Option<Instant>>);

impl Readback {
    /// When the last one that found everything in place began.
    #[cfg(windows)]
    pub(super) fn last(&self) -> Option<Instant> {
        self.0.get()
    }

    /// `unchanged` says whether Windows has reported a change, `read` asks for the settings.
    pub fn check(
        &self,
        unchanged: impl Fn() -> Result<()>,
        read: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let last = self.0.take();
        if readback_due(last, Instant::now()) {
            return self.renew(unchanged, read);
        }
        unchanged()?;
        self.0.set(last);
        Ok(())
    }

    /// Asks also when the last time was a moment ago. After a failure the next check does.
    pub(super) fn renew(
        &self,
        unchanged: impl Fn() -> Result<()>,
        read: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.0.set(None);
        let started = Instant::now();
        unchanged()?;
        read()?;
        unchanged()?;
        self.0.set(Some(started));
        Ok(())
    }
}
