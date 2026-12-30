//! The AMD check owns the card until the helper exits, even when a
//! launch cancels it while the kernel is still doing driver work.
use super::{Crashed, Interrupted, TimedOut, UserChild};
use crate::encoder::{CheckBusy, ChildCheck};
use anyhow::Error;
use std::time::Duration;

pub(super) fn admission(error: Error) -> Error {
    if error.is::<CheckBusy>() {
        Interrupted.into()
    } else {
        error
    }
}

fn failed(error: &Error) -> bool {
    error.is::<TimedOut>() || error.is::<Crashed>()
}

pub(super) fn finish(lease: ChildCheck, worker: Box<dyn UserChild>, error: &Error) {
    // A crash, timeout or failed teardown is distinct from a clean
    // negative capability reply, which never comes through this path.
    let bad = failed(error)
        || !error.is::<Interrupted>() && matches!(worker.exit_code(), Ok(Some(code)) if code != 0);
    if bad {
        lease.pause();
    }
    let _ = worker.terminate();
    if worker.wait(Duration::from_millis(100)).is_ok() {
        return;
    }
    lease.pause();
    // A killed task in the kernel can outlive the bounded process
    // destructor. Keep its lease in the reaper until it actually exits.
    std::thread::spawn(move || {
        let _lease = lease;
        while worker.wait(Duration::from_secs(30)).is_err() {
            if matches!(worker.exit_code(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_and_a_busy_gate_defer_the_check_but_a_dead_child_pauses() {
        assert!(admission(CheckBusy.into()).is::<Interrupted>());
        assert!(!failed(&Interrupted.into()));
        assert!(failed(&TimedOut.into()));
        assert!(failed(&Crashed::new("GPU reset").into()));
    }
}
