//! A replacement compositor needs new input objects. Never wait for its
//! registry round trips on the input thread, or replay a partially sent key.
use anyhow::{Result, bail};
use std::{
    sync::{Mutex, PoisonError},
    thread::JoinHandle,
    time::{Duration, Instant},
};

struct State<T> {
    device: Option<T>,
    pending: Option<JoinHandle<Result<T>>>,
    retry: Instant,
}
pub(super) struct Link<T> {
    state: Mutex<State<T>>,
    open: fn() -> Result<T>,
    disconnected: fn(&T) -> bool,
}

impl<T: Send + 'static> Link<T> {
    pub fn new(device: T, open: fn() -> Result<T>, disconnected: fn(&T) -> bool) -> Self {
        Self {
            state: Mutex::new(State {
                device: Some(device),
                pending: None,
                retry: Instant::now(),
            }),
            open,
            disconnected,
        }
    }

    pub fn send<R>(&self, action: impl FnOnce(&mut T) -> Result<R>) -> Result<R> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(task) = state.pending.take_if(|task| task.is_finished()) {
            state.device = Some(
                task.join()
                    .map_err(|_| anyhow::anyhow!("input setup stopped"))??,
            );
        }
        let result = if let Some(device) = &mut state.device {
            let result = action(device);
            if result.is_ok() || !(self.disconnected)(device) {
                return result;
            }
            state.device = None;
            result
        } else {
            Err(anyhow::anyhow!(
                "waiting for the compositor's input devices"
            ))
        };
        // One in-flight attempt. A missing compositor is retried on demand.
        let now = Instant::now();
        if state.pending.is_none() && now >= state.retry {
            state.retry = now + Duration::from_millis(500);
            let open = self.open;
            state.pending = Some(
                std::thread::Builder::new()
                    .name("input reconnect".into())
                    .spawn(move || {
                        crate::process::ensure_streaming_session()?;
                        if rubylight_linux_desktop::gamescope::reserved() {
                            bail!("desktop input is unavailable during a gamescope session")
                        }
                        open()
                    })?,
            );
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    #[test]
    fn one_attempt_for_a_burst_and_no_redirect_for_a_private_game() {
        static OPENED: AtomicUsize = AtomicUsize::new(0);
        let link = Link::new(
            false,
            || {
                OPENED.fetch_add(1, Ordering::SeqCst);
                Ok(true)
            },
            |_| true,
        );
        let send = |live: &mut bool| if *live { Ok(()) } else { bail!("closed") };
        assert!(link.send(send).is_err());
        let deadline = Instant::now() + Duration::from_secs(2);
        while link.send(send).is_err() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(1));
        }
        for _ in 0..100 {
            assert!(link.send::<()>(|_| bail!("closed")).is_err());
        }
        assert_eq!(OPENED.load(Ordering::SeqCst), 1);
        let game = Link::new(false, || panic!("private game"), |_| false);
        assert!(game.send(send).is_err());
        assert!(game.state.lock().unwrap().pending.is_none());
    }
}
