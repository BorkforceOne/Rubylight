//! The AMD check owns the card until the helper exits, even when a
//! launch cancels it while the kernel is still doing driver work.
use super::{Crashed, Interrupted, SessionNotReady, TimedOut, UserChild};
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

// Let the existing bounded sign-in retry handle a helper that could
// not receive its task. The driver has not been tested yet.
pub(super) fn before_dispatch(error: Error) -> Error {
    if error.is::<Crashed>() || error.is::<TimedOut>() {
        SessionNotReady(error.to_string()).into()
    } else {
        error
    }
}

fn failed(dispatched: bool, error: &Error, code: Option<u32>) -> bool {
    dispatched
        && (error.is::<TimedOut>()
            || error.is::<Crashed>()
            || crate::device_loss::DeviceLost::from_error(error).is_some_and(|loss| loss.fatal())
            || !error.is::<Interrupted>() && code.is_some_and(|c| c != 0))
}

// Inspect the exit code before sending terminate. A child already dead on
// wake was not killed by our cancellation.
fn crashed_on_wake(dispatched: bool, retired: bool, code: Option<u32>) -> bool {
    dispatched && retired && code.is_some_and(|status| status != 0)
}

pub(super) fn finish(
    lease: ChildCheck,
    worker: Box<dyn UserChild>,
    dispatched: bool,
    error: &Error,
) {
    // Before the request reaches the helper no driver call is at fault.
    let code = worker.exit_code().ok().flatten();
    if failed(dispatched, error, code) || crashed_on_wake(dispatched, lease.retired(), code) {
        lease.pause();
    }
    if code.is_some() {
        return;
    }
    let _ = worker.terminate();
    keep_until_exit(
        move || {
            if dispatched {
                lease.pause();
            }
        },
        move |limit| worker.wait(limit).is_ok() || matches!(worker.exit_code(), Ok(Some(_))),
    );
}

// A connecting player can cancel a healthy check. Give the driver the
// same two seconds as the launch gate to release the child. Keep the
// lease (captured by pause) until the kernel confirms exit even then.
fn keep_until_exit(
    pause: impl Fn() + Send + 'static,
    mut exited: impl FnMut(Duration) -> bool + Send + 'static,
) {
    std::thread::spawn(move || {
        if !exited(Duration::from_secs(2)) {
            pause();
            while !exited(Duration::from_secs(30)) {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        drop(pause);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{RecvTimeoutError, channel};
    use std::time::Instant;

    #[test]
    fn cancellation_gives_a_slow_child_time_to_close_for_the_next_stream() {
        let (pause, lease) = channel();
        let (exit, child) = channel();
        keep_until_exit(
            move || pause.send(()).unwrap(),
            move |limit| child.recv_timeout(limit).is_ok(),
        );
        std::thread::sleep(Duration::from_millis(500));
        exit.send(()).unwrap();
        assert_eq!(
            lease.recv_timeout(Duration::from_secs(1)),
            Err(RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_stuck_child_pauses_after_two_seconds_and_retains_its_lease_until_exit() {
        let (pause, lease) = channel();
        let (exit, child) = channel();
        let started = Instant::now();
        keep_until_exit(
            move || pause.send(()).unwrap(),
            move |limit| child.recv_timeout(limit).is_ok(),
        );
        lease.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(started.elapsed() >= Duration::from_secs(2));
        assert_eq!(lease.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty));
        exit.send(()).unwrap();
        assert_eq!(
            lease.recv_timeout(Duration::from_secs(1)),
            Err(RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_dispatched_child_dead_before_sleep_cancellation_blocks_the_next_mode() {
        assert!(crashed_on_wake(true, true, Some(134)));
        assert!(!crashed_on_wake(true, true, None));
        assert!(!crashed_on_wake(true, true, Some(0)));
        assert!(!crashed_on_wake(false, true, Some(134)));
        assert!(!crashed_on_wake(true, false, Some(134)));
    }

    #[test]
    fn only_a_crash_after_dispatch_counts_against_the_driver() {
        assert!(admission(CheckBusy.into()).is::<Interrupted>());
        assert!(!failed(true, &Interrupted.into(), Some(9)));
        for error in [Error::new(TimedOut), Crashed::new("GPU reset").into()] {
            assert!(!failed(false, &error, Some(1)));
            assert!(failed(true, &error, None));
            assert!(before_dispatch(error).is::<SessionNotReady>());
        }
    }
}
