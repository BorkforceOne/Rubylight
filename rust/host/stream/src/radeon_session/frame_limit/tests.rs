//! The driver's frame limit from a stream's start to its end, on a fake NVIDIA global profile.
use super::super::release::tests::{Profile, attach};
use super::*;
use crate::radeon_session::Radeon;
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
};

const FRL_FPS: u32 = 0x1083_5002;
const LONG: Duration = Duration::from_secs(20);
const QUICK: Timing = Timing {
    linger: Duration::from_millis(1),
    retries: [Duration::from_millis(1), Duration::from_millis(1)],
    restore_again: Duration::from_millis(20),
};
type Report = Option<(u32, Standing)>;

/// A host whose limiter wants what a test says.
struct Host {
    radeon: Radeon,
    profile: Profile,
    directory: PathBuf,
    wanted: Arc<AtomicU32>,
    reports: Arc<(Mutex<Vec<Report>>, Condvar)>,
    /// Whether the crash watcher looks after the driver, at each of its changes.
    watched: Arc<Mutex<Vec<bool>>>,
}
impl Host {
    fn new(user: Option<u32>) -> Self {
        Self::with(user, QUICK)
    }
    fn with(user: Option<u32>, timing: Timing) -> Self {
        let directory = std::env::temp_dir().join(format!("rl-frl-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let host = Self {
            radeon: Radeon::default(),
            profile: Profile::default(),
            directory,
            wanted: Arc::default(),
            reports: Arc::default(),
            watched: Arc::default(),
        };
        if let Some(fps) = user {
            host.set_on_pc(fps);
        }
        attach(&host.radeon, &host.profile, &host.directory);
        let (wanted, reports) = (host.wanted.clone(), host.reports.clone());
        let (watched, profile) = (host.watched.clone(), host.profile.clone());
        host.radeon.follow_with(
            Limiter {
                wanted: Box::new(move || {
                    Some(wanted.load(Ordering::SeqCst)).filter(|fps| *fps != 0)
                }),
                report: Box::new(move |report| {
                    reports.0.lock().unwrap().push(report);
                    reports.1.notify_all();
                }),
                watch: Box::new(move |on| {
                    // Noted before the write, forgotten only after the restore.
                    let limit = profile.values.lock().unwrap().get(&FRL_FPS).copied();
                    assert!(
                        limit != Some(60) && (!on || limit == user),
                        "{limit:?} at {on}"
                    );
                    watched.lock().unwrap().push(on);
                    Ok(())
                }),
            },
            timing,
        );
        host
    }
    fn limit(&self) -> Option<u32> {
        self.profile.values.lock().unwrap().get(&FRL_FPS).copied()
    }
    fn set_on_pc(&self, fps: u32) {
        self.profile.values.lock().unwrap().insert(FRL_FPS, fps);
    }
    /// The limiter wants `fps` from now on, 0 for nothing. Returns what the thread answers.
    fn want(&self, fps: u32) -> Report {
        self.answer(|| {
            self.wanted.store(fps, Ordering::SeqCst);
            self.radeon.frame_limit.get().unwrap().look();
        })
    }
    fn answer(&self, act: impl FnOnce()) -> Report {
        let before = self.reports.0.lock().unwrap().len();
        act();
        let reports = self.reports.0.lock().unwrap();
        let (reports, waited) = self
            .reports
            .1
            .wait_timeout_while(reports, LONG, |reports| reports.len() == before)
            .unwrap();
        assert!(!waited.timed_out(), "the thread did not answer");
        reports[before].clone()
    }
    fn journaled(&self) -> usize {
        self.radeon.worker().unwrap().pending(LONG).unwrap().len()
    }
}
impl Drop for Host {
    fn drop(&mut self) {
        self.radeon.stop_frame_limit(LONG);
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
fn holds(wanted: u32, fps: u32, own: bool) -> Report {
    Some((wanted, Standing::Holds { fps, own }))
}

#[test]
fn a_stream_sets_the_limit_and_its_end_puts_the_users_back() {
    for user in [None, Some(0), Some(144), Some(5000)] {
        let host = Host::new(user);
        assert_eq!(host.want(60), holds(60, 60, false), "{user:?}");
        assert_eq!(host.limit(), Some(60));
        assert_eq!(host.journaled(), 1);
        // The stream's rate changes while it runs: the original stays the user's.
        assert_eq!(host.want(120), holds(120, 120, false));
        assert_eq!(host.limit(), Some(120));
        assert_eq!(host.want(0), None);
        assert_eq!(host.limit(), user, "an unset limit is unset again");
        assert_eq!(host.journaled(), 0);
        let watched = host.watched.lock().unwrap().clone();
        assert_eq!(
            (watched.first(), watched.last()),
            (Some(&true), Some(&false))
        );
    }
}

#[test]
fn the_users_own_lower_limit_stays() {
    for own in [50, 60] {
        let host = Host::new(Some(own));
        assert_eq!(host.want(60), holds(60, own, true));
        assert_eq!(host.journaled(), 0);
        assert_eq!(host.want(0), None);
        assert_eq!(host.limit(), Some(own));
        assert!(host.watched.lock().unwrap().is_empty());
    }
}

#[test]
fn a_change_made_on_the_pc_during_the_stream_wins() {
    let host = Host::new(None);
    host.want(60);
    host.set_on_pc(90);
    // Also over the stream's next rate.
    assert_eq!(host.want(120), holds(120, 90, true));
    assert_eq!(host.want(0), None);
    assert_eq!(host.limit(), Some(90));
    assert_eq!(host.journaled(), 0);
}

#[test]
fn a_limit_a_device_chooses_takes_over_and_gives_way_again() {
    let host = Host::new(Some(200));
    host.want(60);
    let choose = |fps| Change {
        id: SETTING.into(),
        value: Value::Int(fps),
    };
    let chosen = host.answer(|| {
        host.radeon.apply("tablet", 0, vec![choose(90)]).unwrap();
    });
    assert_eq!(chosen, holds(60, 90, true));
    let back = host.answer(|| {
        host.radeon.restore_now("tablet").unwrap();
    });
    assert_eq!(back, holds(60, 60, false));
    assert_eq!(host.limit(), Some(60));
    assert_eq!(host.want(0), None);
    assert_eq!(host.limit(), Some(200));
}

#[test]
fn a_reconnect_leaves_the_driver_alone() {
    let host = Host::with(
        None,
        Timing {
            linger: LONG,
            ..QUICK
        },
    );
    host.want(60);
    host.wanted.store(0, Ordering::SeqCst);
    let limit = host.radeon.frame_limit.get().unwrap();
    limit.look();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(host.limit(), Some(60));
    host.wanted.store(60, Ordering::SeqCst);
    limit.look();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(host.limit(), Some(60));
    // The host stops: it doesn't linger.
    host.radeon.shutdown(LONG);
    assert_eq!(host.limit(), None);
    assert_eq!(host.watched.lock().unwrap().last(), Some(&false));
}

#[test]
fn a_refused_write_is_tried_again_and_reported() {
    let host = Host::with(
        Some(0),
        Timing {
            retries: [LONG, LONG],
            ..QUICK
        },
    );
    host.profile.read_only.store(true, Ordering::SeqCst);
    let Some((60, Standing::Failed(error))) = host.want(60) else {
        panic!("a refused write is a failure");
    };
    assert!(error.contains("read-only"), "{error}");
    assert_eq!(host.limit(), Some(0));
    // Another rate asks at once, and the profile takes it now.
    host.profile.read_only.store(false, Ordering::SeqCst);
    assert_eq!(host.want(75), holds(75, 75, false));

    let host = Host::new(Some(0));
    host.profile.read_only.store(true, Ordering::SeqCst);
    host.want(60);
    host.profile.read_only.store(false, Ordering::SeqCst);
    let until = Instant::now() + LONG;
    // By itself, unless both retries were quicker than this test.
    while host.limit() != Some(60) && host.reports.0.lock().unwrap().len() < 3 {
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_failed_restore_is_tried_again_until_the_user_has_their_limit() {
    let host = Host::new(Some(144));
    host.want(60);
    host.profile.read_only.store(true, Ordering::SeqCst);
    host.wanted.store(0, Ordering::SeqCst);
    host.radeon.frame_limit.get().unwrap().look();
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!(host.limit(), Some(60));
    assert_eq!(host.journaled(), 1);
    assert_eq!(host.watched.lock().unwrap().last(), Some(&true));
    let released = host.answer(|| host.profile.read_only.store(false, Ordering::SeqCst));
    assert_eq!(released, None);
    assert_eq!(host.limit(), Some(144));
    assert_eq!(host.watched.lock().unwrap().last(), Some(&false));
}
