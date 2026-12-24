//! Unit tests for gamepad thread PnP recovery scheduling and dead-handle teardown (#138).

use super::*;
use crate::input::GamepadThread;
use butterpollo_session::{
    gamepad_thread::testing::{self, Polling, arrival},
    idle_gamepad as idle,
};
use std::sync::atomic::AtomicUsize;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

struct RecoveringPads {
    plugged: bool,
    log: Arc<Mutex<Vec<String>>>,
}
static RECOVERING_FLAG: AtomicBool = AtomicBool::new(false);
static RECOVER_CALLS: AtomicUsize = AtomicUsize::new(0);
static DROP_BEFORE_RECOVER: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
static RECOVERY_TEST_LOCK: Mutex<()> = Mutex::new(());

impl Pads<WaitSource> for RecoveringPads {
    fn apply(&mut self, event: &Event) -> Result<()> {
        if let Event::Arrival { id, .. } = event {
            self.plugged = true;
            self.log.lock().unwrap().push(format!("arrival {id}"));
        }
        Ok(())
    }
    idle!(refresh feedback motion_supported release_all);
    fn plugged(&self) -> bool {
        self.plugged
    }
    fn recovering_driver() -> bool {
        RECOVERING_FLAG.load(Ordering::SeqCst)
    }
}

struct LosingPads {
    lost: bool,
    present: bool,
}
impl Drop for LosingPads {
    fn drop(&mut self) {
        DROP_BEFORE_RECOVER.lock().unwrap().push("drop");
    }
}
impl Pads<WaitSource> for LosingPads {
    fn apply(&mut self, _event: &Event) -> Result<()> {
        self.lost = true;
        anyhow::bail!("handle refused")
    }
    idle!(refresh feedback motion_supported release_all);
    fn plugged(&self) -> bool {
        false
    }
    fn lost(&self) -> bool {
        self.lost
    }
    fn driver_present(&self) -> bool {
        self.present
    }
    fn recover_driver() -> bool {
        DROP_BEFORE_RECOVER.lock().unwrap().push("recover");
        RECOVER_CALLS.fetch_add(1, Ordering::SeqCst);
        true
    }
    fn recovering_driver() -> bool {
        false
    }
}

/// The thread over what `open` returns at its first, second, ... call, the count of those calls,
/// and its warnings.
fn thread_over<P: Pads<WaitSource> + 'static>(
    backoff: [Duration; 4],
    reopen: Duration,
    mut open: impl FnMut(usize) -> Result<P> + Send + 'static,
) -> (
    GamepadThread,
    Arc<AtomicUsize>,
    Arc<butterpollo_session::session::Warnings>,
) {
    let opens = Arc::new(AtomicUsize::new(0));
    let warnings = Arc::new(butterpollo_session::session::Warnings::default());
    let counted = opens.clone();
    let thread = testing::spawn_polled::<Gamepads, _>(
        move || open(counted.fetch_add(1, Ordering::SeqCst) + 1),
        warnings.clone(),
        Polling {
            every: Duration::from_millis(5),
            backoff,
            reopen,
        },
    )
    .unwrap();
    (thread, opens, warnings)
}
/// Waits until `counter` moves, `limit` at most.
fn wait_for_count(counter: &AtomicUsize, limit: Duration) {
    let deadline = Instant::now() + limit;
    while counter.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn fresh_session_retries_automatically_while_pnp_recovery_is_in_progress() {
    let _guard = RECOVERY_TEST_LOCK.lock().unwrap();
    RECOVERING_FLAG.store(true, Ordering::SeqCst);
    let log = Arc::new(Mutex::new(Vec::new()));
    let pads_log = log.clone();
    let (thread, attempts, warnings) = thread_over(
        Polling::default().backoff,
        Duration::from_millis(15),
        move |attempt| {
            if attempt < 3 {
                anyhow::bail!("virtual gamepad unavailable during recovery (0x80070103)");
            }
            RECOVERING_FLAG.store(false, Ordering::SeqCst);
            Ok(RecoveringPads {
                plugged: false,
                log: pads_log.clone(),
            })
        },
    );

    // Only one Arrival is sent; with recovery active the thread must retry at
    // `poll.reopen` instead of sleeping forever or waiting `poll.backoff`.
    thread.send(arrival(0, 2, 0));
    assert!(
        thread.wait_ready(1, Duration::from_secs(2)),
        "fresh session did not reopen automatically after PnP recovery completed"
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 3);
    assert_eq!(*log.lock().unwrap(), vec!["arrival 0".to_owned()]);
    assert!(
        warnings
            .snapshot()
            .into_iter()
            .all(|warning| warning.code != "input_gamepad"),
        "input_gamepad warning should clear once recovery opens the driver"
    );
}

#[test]
fn fresh_session_stops_fast_polling_once_recovery_is_no_longer_active() {
    let _guard = RECOVERY_TEST_LOCK.lock().unwrap();
    RECOVERING_FLAG.store(false, Ordering::SeqCst);
    let (thread, attempts, _warnings) = thread_over(
        Polling::default().backoff,
        Duration::from_millis(10),
        |_| -> Result<RecoveringPads> { anyhow::bail!("driver missing or exhausted") },
    );

    thread.send(arrival(0, 1, 0));
    wait_for_count(&attempts, Duration::from_secs(1));
    std::thread::sleep(Duration::from_millis(60));
    assert_eq!(
        attempts.load(Ordering::SeqCst),
        1,
        "must not spin when PnP recovery is not active"
    );
    drop(thread);
}

#[test]
fn forget_lost_drops_refused_handle_before_requesting_pnp_recovery() {
    let _guard = RECOVERY_TEST_LOCK.lock().unwrap();
    DROP_BEFORE_RECOVER.lock().unwrap().clear();
    RECOVER_CALLS.store(0, Ordering::SeqCst);
    let (thread, _opens, _warnings) =
        thread_over(Polling::default().backoff, Duration::from_secs(1), |open| {
            if open > 1 {
                anyhow::bail!("still restarting")
            }
            Ok(LosingPads {
                lost: false,
                present: false,
            })
        });

    thread.send(arrival(0, 2, 0));
    wait_for_count(&RECOVER_CALLS, Duration::from_secs(2));
    drop(thread);
    assert_eq!(
        *DROP_BEFORE_RECOVER.lock().unwrap(),
        vec!["drop", "recover"],
        "the refused handle must close before PnP recovery starts"
    );
}

/// Pads that lose the driver at the arrival on their first open and play from the second on. With
/// `CRASHED` the driver's process ended and PnP recovery runs, else it had no more items.
struct LostOnce<const CRASHED: bool> {
    opened: usize,
    lost: bool,
    log: Arc<Mutex<Vec<String>>>,
}
impl<const CRASHED: bool> Pads<WaitSource> for LostOnce<CRASHED> {
    fn apply(&mut self, event: &Event) -> Result<()> {
        use crate::input::gamepad_backend::{driver_lost, fake, plug_error};
        if let Event::Arrival { id, .. } = event {
            if self.opened == 1 {
                let err = if CRASHED {
                    #[cfg(windows)]
                    {
                        use windows::Win32::Foundation::ERROR_DRIVER_PROCESS_TERMINATED;
                        crate::input::gamepad_backend::driver_error(
                            ERROR_DRIVER_PROCESS_TERMINATED.into(),
                        )
                    }
                    #[cfg(target_os = "linux")]
                    fake::refused()
                } else {
                    plug_error(fake::no_more_entries())
                };
                self.lost = driver_lost(&err);
                return Err(err);
            }
            self.log
                .lock()
                .unwrap()
                .push(format!("{} arrival {id}", self.opened));
        }
        Ok(())
    }
    idle!(refresh feedback motion_supported release_all);
    fn plugged(&self) -> bool {
        !self.lost && self.opened > 1
    }
    fn lost(&self) -> bool {
        self.lost
    }
    fn driver_present(&self) -> bool {
        !CRASHED || self.opened > 1
    }
    fn recover_driver() -> bool {
        CRASHED
    }
}
/// One arrival is enough: the handle closes, opens again and gets the arrival replayed.
fn plays_after_one_loss<const CRASHED: bool>(
    backoff: [Duration; 4],
    reopen: Duration,
    expected: &str,
) {
    let _guard = RECOVERY_TEST_LOCK.lock().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let pads_log = log.clone();
    let (thread, opens, warnings) = thread_over(backoff, reopen, move |opened| {
        Ok(LostOnce::<CRASHED> {
            opened,
            lost: false,
            log: pads_log.clone(),
        })
    });
    thread.send(arrival(0, 2, 0xfb));
    assert!(thread.wait_ready(1, Duration::from_secs(2)), "{expected}");
    assert_eq!(opens.load(Ordering::SeqCst), 2);
    assert_eq!(*log.lock().unwrap(), vec!["2 arrival 0".to_owned()]);
    assert!(warnings.snapshot().is_empty());
}

#[test]
fn create_controller_0x80070103_reopens_handle_and_recovers_controller() {
    plays_after_one_loss::<false>(
        [25, 50, 100, 200].map(Duration::from_millis),
        Duration::from_millis(10),
        "0x80070103 on create_controller must close handle, reopen, and replay arrival",
    );
}

#[test]
fn forget_lost_uses_fast_reopen_while_pnp_recovery_is_active() {
    // Intentionally huge backoff so the test fails if `forget_lost` ignores
    // `poll.reopen` after `recover_driver()` returns true (#310).
    plays_after_one_loss::<true>(
        [30, 30, 30, 60].map(Duration::from_secs),
        Duration::from_millis(15),
        "0x8007050B with active PnP recovery must reopen at poll.reopen instead of sleeping through backoff",
    );
}

/// Pads whose driver refuses for good only with the words [`FOR_GOOD`].
struct Answering {
    plugged: bool,
}
const FOR_GOOD: &str = "started without the rights";
impl Pads<WaitSource> for Answering {
    fn apply(&mut self, _event: &Event) -> Result<()> {
        self.plugged = true;
        Ok(())
    }
    idle!(refresh feedback motion_supported release_all);
    fn plugged(&self) -> bool {
        self.plugged
    }
    fn recovering_driver() -> bool {
        true
    }
    fn refused_for_good(error: &anyhow::Error) -> bool {
        error.to_string() == FOR_GOOD
    }
}

/// A host started without administrator rights knew after 30 ms that no controller would come, and
/// the launch still waited out its 12 s.
#[test]
fn a_launch_does_not_wait_for_a_driver_that_refuses_for_good() {
    let refuse = Arc::new(AtomicBool::new(true));
    let refusing = refuse.clone();
    let (thread, _opens, _warnings) = thread_over(
        Polling::default().backoff,
        Duration::from_secs(60),
        move |_| {
            // The launch waits already when the answer comes.
            std::thread::sleep(Duration::from_millis(100));
            if refusing.load(Ordering::SeqCst) {
                anyhow::bail!(FOR_GOOD);
            }
            Ok(Answering { plugged: false })
        },
    );
    let wait = Duration::from_secs(12);
    for launch in 1..=2 {
        let began = Instant::now();
        thread.activate();
        thread.send(arrival(0, 2, 0));
        assert!(!thread.wait_ready(1, wait));
        assert!(began.elapsed() < wait / 2, "launch {launch} waited");
        assert!(thread.refused_for_good());
    }
    // Every launch asks the driver again.
    refuse.store(false, Ordering::SeqCst);
    thread.activate();
    thread.send(arrival(0, 2, 0));
    assert!(thread.wait_ready(1, wait));
    assert!(!thread.refused_for_good());
}

/// Whatever may pass within the launch's time keeps it.
#[test]
fn a_launch_waits_for_a_driver_that_refuses_once() {
    let (thread, opens, _warnings) = thread_over(
        Polling::default().backoff,
        Duration::from_millis(100),
        |open| match open {
            1 => anyhow::bail!("still starting"),
            _ => Ok(Answering { plugged: false }),
        },
    );
    thread.activate();
    thread.send(arrival(0, 2, 0));
    assert!(thread.wait_ready(1, Duration::from_secs(12)));
    assert_eq!(opens.load(Ordering::SeqCst), 2);
    assert!(!thread.refused_for_good());
}
