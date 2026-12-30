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
    keep_until_exit(lease, move || {
        worker.wait(Duration::from_secs(30)).is_ok() || matches!(worker.exit_code(), Ok(Some(_)))
    });
}

fn keep_until_exit(lease: impl Send + 'static, mut exited: impl FnMut() -> bool + Send + 'static) {
    std::thread::spawn(move || {
        while !exited() {
            std::thread::sleep(Duration::from_millis(100));
        }
        drop(lease);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_killed_worker_retains_its_lease_until_the_kernel_reports_exit() {
        use std::sync::mpsc::{TryRecvError, channel};
        let (lease, held) = channel::<()>();
        let (exit, killed) = channel::<()>();
        let (start, waiting) = channel();
        keep_until_exit(lease, move || {
            start.send(()).unwrap();
            killed.recv().is_ok()
        });
        waiting.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(held.try_recv(), Err(TryRecvError::Empty));
        exit.send(()).unwrap();
        assert_eq!(
            held.recv_timeout(Duration::from_secs(2)),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn cancellation_and_a_busy_gate_defer_the_check_but_a_dead_child_pauses() {
        assert!(admission(CheckBusy.into()).is::<Interrupted>());
        assert!(!failed(&Interrupted.into()));
        assert!(failed(&TimedOut.into()));
        assert!(failed(&Crashed::new("GPU reset").into()));
    }
}
