//! Shared, bounded driver discovery. Never hold the cache lock across SetupAPI,
//! CreateFile, an IOCTL, or CloseHandle. A stalled driver gets one worker.

use super::rubylight_vdd::Control;
use rubylight_vdisplay_proto::control::InfoReply;
use std::sync::{Arc, Condvar, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

// Ten of the recovery loop's 100 ms polling intervals allow for cold
// WUDFHost startup without making launch wait for a 10 s IOCTL timeout.
const LAUNCH: Duration = Duration::from_secs(1);
const STATUS: Duration = Duration::from_millis(150);
type Repair = Arc<OnceLock<Instant>>;
type Answer = Result<InfoReply, Arc<anyhow::Error>>;

#[derive(Default)]
struct State {
    last: Option<(Instant, Answer)>,
    busy: bool,
    launch: bool,
    repair: Repair,
}

#[derive(Default)]
struct Probe {
    state: Mutex<State>,
    changed: Condvar,
}

impl Probe {
    fn read(
        self: &Arc<Self>,
        launch: bool,
        wait: Duration,
        query: impl Fn(bool, &OnceLock<Instant>) -> Answer + Send + 'static,
    ) -> Option<Answer> {
        let mut state = self.state.lock().unwrap();
        if !launch
            && let Some((at, answer)) = &state.last
            && at.elapsed() < Duration::from_secs(2)
        {
            return Some(answer.clone());
        }
        if !state.busy {
            state.busy = true;
            state.launch = launch;
            state.repair = Repair::default();
            let repair = state.repair.clone();
            let probe = self.clone();
            if std::thread::Builder::new()
                .name("display-probe".into())
                .spawn(move || {
                    let mut result = query(launch, &repair);
                    let mut state = probe.state.lock().unwrap();
                    // A launch may have joined a read-only probe. Let this same
                    // worker try repair on failure, only on that launch's behalf.
                    if !launch && state.launch && result.is_err() {
                        drop(state);
                        result = query(true, &repair);
                        state = probe.state.lock().unwrap();
                    }
                    state.last = Some((Instant::now(), result));
                    state.busy = false;
                    probe.changed.notify_all();
                })
                .is_err()
            {
                state.busy = false;
                return None;
            }
        }
        state.launch |= launch;
        let repair = state.repair.clone();
        // Discovery can use the previous answer. Creating a display needs
        // a current response, or the next open could block the launch again.
        if launch || state.last.is_none() {
            state = self
                .changed
                .wait_timeout_while(state, wait, |s| s.busy)
                .unwrap()
                .0;
        }
        if launch
            && state.busy
            && let Some(until) = repair.get()
        {
            state = self
                .changed
                .wait_timeout_while(
                    state,
                    until.saturating_duration_since(Instant::now()),
                    |s| s.busy && Arc::ptr_eq(&s.repair, &repair),
                )
                .unwrap()
                .0;
        }
        if launch && state.busy {
            return None;
        }
        state.last.as_ref().map(|(_, answer)| answer.clone())
    }
}

pub(super) fn read(launch: bool) -> Option<Answer> {
    static PROBE: LazyLock<Arc<Probe>> = LazyLock::new(Arc::default);
    PROBE.read(
        launch,
        if launch { LAUNCH } else { STATUS },
        |launch, repair| {
            if launch {
                Control::open_for_launch(repair)
            } else {
                Control::open()
            }
            .map(|c| c.info)
            .map_err(Arc::new)
        },
    )
}

/// A named virtual output skips discovery, and even a successful probe
/// cannot guarantee the next open will work. Return an owned handle only to
/// a caller still waiting for it. Never retain one in the discovery cache.
pub(super) fn open_for_create() -> anyhow::Result<Control> {
    use std::sync::mpsc::{self, SyncSender};
    type Reply = (SyncSender<anyhow::Result<Control>>, Repair);
    static OPENER: LazyLock<std::io::Result<SyncSender<Reply>>> = LazyLock::new(|| {
        let (send, requests) = mpsc::sync_channel::<Reply>(1);
        std::thread::Builder::new()
            .name("display-open".into())
            .spawn(move || {
                for (reply, repair) in requests {
                    let _ = reply.send(Control::open_for_launch(&repair));
                }
            })?;
        Ok(send)
    });
    let (reply, result) = mpsc::sync_channel(0);
    let repair = Repair::default();
    OPENER
        .as_ref()
        .map_err(|error| anyhow::anyhow!("{error}"))?
        .try_send((reply, repair.clone()))
        .map_err(|_| anyhow::anyhow!("display driver is busy"))?;
    wait_for_open(result, &repair, LAUNCH)
}

pub(super) fn wait_for_open<T>(
    result: std::sync::mpsc::Receiver<anyhow::Result<T>>,
    repair: &OnceLock<Instant>,
    wait: Duration,
) -> anyhow::Result<T> {
    result
        .recv_timeout(wait)
        .or_else(|e| match repair.get() {
            Some(until) => result.recv_timeout(until.saturating_duration_since(Instant::now())),
            None => Err(e),
        })
        .map_err(|_| anyhow::anyhow!("the virtual display driver did not respond"))?
}

#[test]
fn stalled_refresh_keeps_the_last_answer_without_launching_more_workers() {
    let probe = Arc::new(Probe::default());
    let (release, blocked) = std::sync::mpsc::channel();
    probe.state.lock().unwrap().last = Some((
        Instant::now() - Duration::from_secs(3),
        Err(Arc::new(anyhow::anyhow!("previous"))),
    ));
    let last = probe.read(false, Duration::ZERO, move |launch, _| {
        if !launch {
            blocked.recv().unwrap();
        }
        Err(Arc::new(anyhow::anyhow!("new")))
    });
    assert_eq!(last.unwrap().unwrap_err().to_string(), "previous");
    for _ in 0..100 {
        assert!(
            probe
                .read(true, Duration::ZERO, |_, _| panic!("duplicate"))
                .is_none()
        );
    }
    release.send(()).unwrap();
    let state = probe
        .changed
        .wait_timeout_while(probe.state.lock().unwrap(), Duration::from_secs(2), |s| {
            s.busy
        })
        .unwrap()
        .0;
    assert_eq!(
        state
            .last
            .as_ref()
            .unwrap()
            .1
            .as_ref()
            .unwrap_err()
            .to_string(),
        "new"
    );
}

#[test]
fn launch_joins_repair_beyond_cold_start_but_status_does_not() {
    let probe = Arc::new(Probe::default());
    let (start_repair, ready) = std::sync::mpsc::channel();
    assert!(
        probe
            .read(true, Duration::ZERO, move |_, repair| {
                ready.recv().unwrap();
                repair.set(Instant::now() + Duration::from_secs(3)).unwrap();
                std::thread::sleep(LAUNCH + 2 * STATUS);
                Ok(InfoReply {
                    magic: 0,
                    protocol_version: 0,
                    watchdog_timeout_ms: 0,
                    max_monitors: 1,
                    max_ring_slots: 0,
                    caps: 0,
                    driver_version: 0,
                })
            })
            .is_none()
    );
    start_repair.send(()).unwrap();
    let start = Instant::now();
    assert!(
        probe
            .read(false, STATUS, |_, _| panic!("duplicate"))
            .is_none()
    );
    assert!(start.elapsed() < LAUNCH);
    assert!(matches!(
        probe.read(true, LAUNCH, |_, _| panic!("duplicate")),
        Some(Ok(_))
    ));
}

#[test]
fn stalled_handshake_without_repair_has_only_the_cold_start_budget() {
    let probe = Arc::new(Probe::default());
    let (release, blocked) = std::sync::mpsc::channel();
    let start = Instant::now();
    assert!(
        probe
            .read(true, LAUNCH, move |_, _| {
                blocked.recv().unwrap();
                Err(Arc::new(anyhow::anyhow!("released")))
            })
            .is_none()
    );
    release.send(()).unwrap();
    assert!(start.elapsed() < Duration::from_secs(2));
}
