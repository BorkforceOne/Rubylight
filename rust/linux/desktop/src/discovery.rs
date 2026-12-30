//! A compositor may never answer its first registry round trip. One opener
//! per connection, independent deadlines for readers, no lock over I/O.
use anyhow::{Result, bail};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

enum State<T> {
    Empty,
    Opening(Instant),
    Ready(Arc<T>),
    Failed(Instant, String),
}

pub(crate) struct Discovery<T> {
    state: Mutex<State<T>>,
    changed: Condvar,
}

impl<T: Send + Sync + 'static> Discovery<T> {
    pub(crate) const fn new() -> Self {
        Self {
            state: Mutex::new(State::Empty),
            changed: Condvar::new(),
        }
    }

    pub(crate) fn get(
        &'static self,
        deadline: Instant,
        valid: impl Fn(&T) -> bool,
        open: impl FnOnce() -> Result<Arc<T>> + Send + 'static,
    ) -> Result<Arc<T>> {
        self.get_until(deadline, valid, open, || false)
    }

    pub(crate) fn unavailable(&self) -> bool {
        match *self.state.lock().unwrap_or_else(PoisonError::into_inner) {
            State::Opening(at) => at.elapsed() >= Duration::from_millis(50),
            State::Failed(until, _) => Instant::now() < until + Duration::from_secs(5),
            _ => false,
        }
    }

    pub(crate) fn get_until(
        &'static self,
        deadline: Instant,
        valid: impl Fn(&T) -> bool,
        open: impl FnOnce() -> Result<Arc<T>> + Send + 'static,
        stopped: impl Fn() -> bool,
    ) -> Result<Arc<T>> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match &*state {
            State::Ready(value) if valid(value) => return Ok(value.clone()),
            State::Opening(_) => (),
            State::Failed(until, why) if Instant::now() < *until => bail!("{why}"),
            _ => {
                *state = State::Opening(Instant::now());
                if let Err(error) = std::thread::Builder::new()
                    .name("display discovery".into())
                    .spawn(move || {
                        let result = open();
                        *self.state.lock().unwrap_or_else(PoisonError::into_inner) = match result {
                            Ok(value) => State::Ready(value),
                            Err(error) => State::Failed(
                                Instant::now() + Duration::from_millis(250),
                                format!("{error:#}"),
                            ),
                        };
                        self.changed.notify_all();
                    })
                {
                    *state = State::Empty;
                    return Err(error.into());
                }
            }
        }
        while matches!(*state, State::Opening(_)) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                bail!("the compositor did not answer display discovery");
            }
            state = self
                .changed
                .wait_timeout(state, left.min(Duration::from_millis(50)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            drop(state);
            if stopped() {
                bail!("display discovery cancelled");
            }
            state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        }
        match &*state {
            State::Ready(value) => Ok(value.clone()),
            State::Failed(_, why) => bail!("{why}"),
            _ => bail!("display discovery stopped"),
        }
    }
}
