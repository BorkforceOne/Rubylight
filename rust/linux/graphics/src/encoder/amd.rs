//! Keep startup checks off the AMD video engine while a stream uses it.
//! A check owns its place through the native encoder's destructor, even if
//! the host stopped waiting for that worker. Streams can run together.
use super::interrupted::{self, messages};
use anyhow::{Result, ensure};
use std::collections::HashMap;
use std::sync::{
    Arc, Condvar, LazyLock, Mutex, Weak,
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
        if !self.gate.paused.swap(true, Ordering::AcqRel) {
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

// A worker can be stuck in the driver while the video thread has already
// requested a rebuild. A weak watch never extends its ownership of the card.
static WORKERS: Mutex<Vec<Weak<Lease>>> = Mutex::new(Vec::new());
pub(super) fn track(lease: &Arc<Lease>) {
    let mut workers = WORKERS.lock().unwrap_or_else(|e| e.into_inner());
    workers.retain(|worker| worker.strong_count() != 0);
    workers.push(Arc::downgrade(lease));
}

pub(super) fn after_wake() {
    let old: Vec<_> = WORKERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|worker| worker.upgrade().is_some_and(|lease| lease.stale()))
        .cloned()
        .collect();
    if !old.is_empty() {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            pause_unclosed(&old);
        });
    }
}
fn pause_unclosed(workers: &[Weak<Lease>]) {
    for lease in workers.iter().filter_map(Weak::upgrade) {
        lease.pause();
    }
}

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
    fn wake_deadline_pauses_only_the_encoder_that_never_closed() {
        use crate::device_loss::DeviceLost;
        // A simulated sleep changes the whole process's device generation.
        if std::env::var_os("RUBYLIGHT_FAKE_AMD_WAKE").is_none() {
            let run = std::process::Command::new(std::env::current_exe().unwrap())
                .env("RUBYLIGHT_FAKE_AMD_WAKE", "1")
                .arg("wake_deadline_pauses_only")
                .output()
                .unwrap();
            assert!(
                run.status.success() && String::from_utf8_lossy(&run.stdout).contains("1 passed"),
                "{run:?}"
            );
            return;
        }
        let fake = |node, check| enter("amf", Some(node), check).unwrap().unwrap();
        let worker = Arc::new(fake("renderD231", false));
        let healthy = Arc::new(fake("renderD232", false));
        track(&worker);
        track(&healthy);
        let child = super::super::ChildCheck(fake("renderD233", true));
        DeviceLost::power_changed(true);
        assert!(child.retired());
        DeviceLost::power_changed(false);
        drop(healthy);
        // Mesa has already ended the dispatched child. This is a genuine
        // failure even though the helper was open before the sleep.
        child.pause();
        drop(child);
        assert!(enter("amf", Some("renderD233"), true).is_err());
        assert_eq!(interrupted::reason("renderD233"), Some(messages::STOPPED));
        assert!(!worker.paused());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !worker.paused() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(interrupted::reason("renderD231"), Some(messages::STOPPED));
        assert!(enter("amf", Some("renderD231"), true).is_err());
        assert!(enter("amf", Some("renderD232"), true).is_ok());
        assert!(retry().is_err());
        drop(worker);
        assert!(retry().unwrap());
    }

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
