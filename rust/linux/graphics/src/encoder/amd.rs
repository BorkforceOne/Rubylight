//! Keep startup checks off the AMD video engine while a stream uses it.
//! A check owns its place through the native encoder's destructor, even if
//! the host stopped waiting for that worker. Streams can run together.
use super::interrupted::{self, messages};
use anyhow::{Result, ensure};
use std::collections::HashMap;
use std::sync::{
    Arc, Condvar, LazyLock, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

#[derive(Default)]
struct Users {
    checking: bool,
    waiting: usize,
    streaming: usize,
    closing: usize,
}

#[derive(Default)]
struct Gate {
    users: Mutex<Users>,
    closed: Condvar,
    paused: AtomicBool,
}

pub(super) struct Lease {
    cycle: rubylight_linux_encode::Card,
    gate: Arc<Gate>,
    closing: AtomicBool,
    check: bool,
    pub(super) recording: Option<std::sync::Arc<super::interrupted::Recording>>,
}

impl Lease {
    // The worker can outlive the session. A following open must wait
    // through native destruction, including on the short desktop handoff.
    pub(super) fn closing(&self) {
        let mut users = self.gate.users.lock().unwrap_or_else(|e| e.into_inner());
        if !self.closing.swap(true, Ordering::Relaxed) {
            users.closing += 1;
        }
    }

    pub(super) fn stale(&self) -> bool {
        self.cycle.stale()
    }

    pub(super) fn pause(&self) {
        if !self.stale() && !self.gate.paused.swap(true, Ordering::AcqRel) {
            interrupted::notify();
        }
    }

    pub(super) fn paused(&self) -> bool {
        self.gate.paused.load(Ordering::Acquire)
    }

    pub(super) fn record(
        &mut self,
        stage: &str,
        settings: &rubylight_linux_encode::Settings,
    ) -> Result<()> {
        self.recording = super::interrupted::begin(stage, settings)?;
        Ok(())
    }
}

/// Fields drop in order. Even on a worker that failed to start, close
/// the codec and its device before admitting the next session.
pub(super) struct Active<T> {
    pub encoder: T,
    pub lease: Option<Arc<Lease>>,
}

#[derive(Debug)]
pub struct CheckBusy;
impl std::fmt::Display for CheckBusy {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("the AMD encoder check yielded to another session")
    }
}
impl std::error::Error for CheckBusy {}

impl Gate {
    fn enter(self: &Arc<Self>, check: bool, limit: Duration) -> Result<Lease> {
        let mut users = self.users.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(!self.paused.load(Ordering::Acquire), messages::STOPPED);
        if check {
            ensure!(
                !users.checking && users.waiting == 0 && users.streaming == 0,
                CheckBusy
            );
            users.checking = true;
        } else {
            users.waiting += 1;
            (users, _) = self
                .closed
                .wait_timeout_while(users, limit, |u| u.checking || u.closing != 0)
                .unwrap_or_else(|e| e.into_inner());
            users.waiting -= 1;
            ensure!(
                !users.checking && users.closing == 0,
                "the previous AMD encoder is still closing"
            );
            ensure!(!self.paused.load(Ordering::Acquire), messages::STOPPED);
            users.streaming += 1;
        }
        Ok(Lease {
            cycle: rubylight_linux_encode::Card::default(),
            gate: self.clone(),
            closing: false.into(),
            check,
            recording: None,
        })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        drop(self.recording.take());
        let mut users = self.gate.users.lock().unwrap_or_else(|e| e.into_inner());
        if *self.closing.get_mut() {
            users.closing -= 1;
            self.gate.closed.notify_all();
        }
        if self.check {
            users.checking = false;
            self.gate.closed.notify_all();
        } else {
            users.streaming -= 1;
        }
    }
}

static CARDS: LazyLock<Mutex<HashMap<String, Arc<Gate>>>> = LazyLock::new(Mutex::default);

pub(super) fn any_paused() -> bool {
    CARDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .any(|gate| gate.paused.load(Ordering::Acquire))
}

pub(super) fn paused(node: &str) -> bool {
    CARDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(node)
        .is_some_and(|gate| gate.paused.load(Ordering::Acquire))
}

impl Gate {
    fn retry(&self) -> Result<bool> {
        let users = self.users.lock().unwrap_or_else(|e| e.into_inner());
        if !self.paused.load(Ordering::Acquire) {
            return Ok(false);
        }
        ensure!(!users.checking && users.streaming == 0, messages::STOPPED);
        self.paused.store(false, Ordering::Release);
        Ok(true)
    }
}

pub(super) fn retry() -> Result<bool> {
    let mut resumed = false;
    for gate in CARDS.lock().unwrap_or_else(|e| e.into_inner()).values() {
        resumed |= gate.retry()?;
    }
    Ok(resumed)
}

pub(super) fn enter(backend: &str, node: Option<&str>, check: bool) -> Result<Option<Lease>> {
    if backend != "amf" {
        return Ok(None);
    }
    let node = node.ok_or_else(|| anyhow::anyhow!("missing AMD render node"))?;
    if let Some(reason) = interrupted::reason(node) {
        interrupted::notify();
        anyhow::bail!(reason);
    }
    let gate = CARDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(node.to_owned())
        .or_default()
        .clone();
    let lease = gate.enter(check, Duration::from_secs(2))?;
    crate::device_loss::DeviceLost::check(Some(node))?;
    Ok(Some(lease))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_leave_no_picture_or_device_in_the_next_stream() {
        struct Fake<'a>(&'a Arc<Gate>, &'a Mutex<Vec<&'static str>>);
        impl Drop for Fake<'_> {
            fn drop(&mut self) {
                for step in ["drain", "close codec", "close device"] {
                    self.1.lock().unwrap().push(step);
                    assert!(self.0.enter(false, Duration::ZERO).is_err());
                }
            }
        }
        let gate = Arc::new(Gate::default());
        for size in [(320, 240), (640, 480), (1920, 1080)] {
            let lease = gate.enter(true, Duration::ZERO).unwrap();
            let log = Mutex::new(vec!["submit"]);
            let (release, stalled) = std::sync::mpsc::channel();
            std::thread::scope(|scope| {
                let log = &log;
                let check = Active {
                    encoder: Fake(&gate, log),
                    lease: Some(Arc::new(lease)),
                };
                scope.spawn(move || {
                    stalled.recv().unwrap();
                    drop(check);
                });
                assert!(gate.enter(false, Duration::ZERO).is_err(), "{size:?}");
                release.send(()).unwrap();
                let _stream = gate.enter(false, Duration::from_secs(2)).unwrap();
                log.lock().unwrap().push("stream");
                let _second = gate.enter(false, Duration::ZERO).unwrap();
                assert!(
                    gate.enter(true, Duration::ZERO)
                        .is_err_and(|e| e.is::<CheckBusy>())
                );
            });
            assert_eq!(
                log.into_inner().unwrap(),
                ["submit", "drain", "close codec", "close device", "stream"]
            );
        }
    }

    #[test]
    fn closing_waits_for_release_and_a_timeout_pauses_only_this_card() -> Result<()> {
        let gate = Arc::new(Gate::default());
        let other = Arc::new(Gate::default());
        let old = gate.enter(false, Duration::ZERO)?;
        let peer = gate.enter(false, Duration::ZERO)?;
        old.closing();
        assert!(gate.enter(false, Duration::ZERO).is_err());
        assert!(!peer.paused());
        drop(old);
        let reopened = gate.enter(false, Duration::ZERO)?;
        reopened.pause();
        assert!(peer.paused());
        assert!(gate.retry().is_err());
        assert!(other.enter(false, Duration::ZERO).is_ok());
        drop((reopened, peer));
        assert!(gate.enter(true, Duration::ZERO).is_err());
        assert!(gate.retry()?);
        assert!(gate.enter(true, Duration::ZERO).is_ok());
        Ok(())
    }
}
