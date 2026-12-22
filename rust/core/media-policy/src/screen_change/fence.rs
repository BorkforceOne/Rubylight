//! Keeps the capture closed while the display changes its size.
//!
//! The display worker closes the fence. The capture worker releases its capture, once every
//! stream let go of its pictures, and parks until the fence opens. A capture that fails and
//! reopens on its own meets the same fence, so none opens in the middle of a mode change.
//! Nothing captured before the fence closed can come after it opens.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Fence {
    /// The capture worker reads this on every pass.
    closed: AtomicBool,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    closed: bool,
    parked: bool,
}

/// The closed fence. Dropping it opens the fence, on every way out.
pub struct Closed<'a>(&'a Fence);

impl Drop for Closed<'_> {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        state.closed = false;
        state.parked = false;
        self.0.closed.store(false, Ordering::Release);
        self.0.changed.notify_all();
    }
}

impl Closed<'_> {
    /// Waits until the capture is gone. False when it was not by `deadline`, or `give_up` said
    /// to stop waiting.
    pub fn wait_parked(&self, deadline: Instant, give_up: impl Fn() -> bool) -> bool {
        self.0.wait(deadline, |state| state.parked, give_up)
    }
}

impl Fence {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `done` came true by `deadline`. `give_up` runs without the lock.
    fn wait(
        &self,
        deadline: Instant,
        done: impl Fn(&State) -> bool,
        give_up: impl Fn() -> bool,
    ) -> bool {
        loop {
            let stop = give_up();
            let state = self.lock();
            if done(&state) {
                return true;
            }
            let now = Instant::now();
            if stop || now >= deadline {
                return false;
            }
            // Short steps: what `give_up` looks at wakes nobody here.
            let step = (deadline - now).min(Duration::from_millis(20));
            drop(
                self.changed
                    .wait_timeout(state, step)
                    .unwrap_or_else(PoisonError::into_inner),
            );
        }
    }

    /// Closes the fence. One display worker uses it, so it is open here.
    pub fn close(&self) -> Closed<'_> {
        let mut state = self.lock();
        state.closed = true;
        state.parked = false;
        self.closed.store(true, Ordering::Release);
        drop(state);
        Closed(self)
    }

    /// Whether the capture has to go now.
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// The capture is released: stays here until the fence opens, `deadline` passes or `stop`
    /// says so. True when the capture may open again.
    pub fn park(&self, deadline: Instant, stop: impl Fn() -> bool) -> bool {
        {
            let mut state = self.lock();
            if !state.closed {
                return true;
            }
            state.parked = true;
        }
        self.changed.notify_all();
        self.wait(deadline, |state| !state.closed, stop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    #[test]
    fn an_open_fence_stops_nobody() {
        let fence = Fence::default();
        assert!(!fence.is_closed());
        assert!(fence.park(Instant::now(), || false));
    }

    #[test]
    fn the_capture_waits_until_the_change_is_over() {
        let fence = Arc::new(Fence::default());
        let closed = fence.close();
        assert!(fence.is_closed());
        assert!(!closed.wait_parked(Instant::now(), || false), "still open");
        let capture = {
            let fence = fence.clone();
            std::thread::spawn(move || fence.park(soon(), || false))
        };
        assert!(closed.wait_parked(soon(), || false));
        assert!(!capture.is_finished());
        drop(closed);
        assert!(capture.join().unwrap());
        assert!(!fence.is_closed());
    }

    #[test]
    fn a_second_change_does_not_count_the_first_ones_capture() {
        let fence = Fence::default();
        let first = fence.close();
        fence.park(Instant::now(), || false);
        assert!(first.wait_parked(Instant::now(), || false));
        drop(first);
        let second = fence.close();
        assert!(!second.wait_parked(Instant::now(), || false));
    }

    #[test]
    fn a_stream_that_ends_leaves_the_fence() {
        let fence = Fence::default();
        let closed = fence.close();
        assert!(!closed.wait_parked(soon(), || true), "nobody waits for it");
        assert!(!fence.park(soon(), || true), "the capture ends too");
        drop(closed);
        assert!(fence.park(Instant::now(), || false));
    }
}
