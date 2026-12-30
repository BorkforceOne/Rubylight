//! Which limit the driver is asked for as RTSS and the streams change, and what is said of it.
use super::super::{limiter_warning, sign_in::PendingSignIn, warning_for_state};
use super::*;
use butterpollo_config::config::Config;
use std::sync::{Mutex, MutexGuard, PoisonError, atomic::AtomicUsize};

fn policy(settings: &str, rate: u32) -> Policy {
    let config = Config::parse(settings).unwrap();
    Policy::resolve(&config, Rate(rate), true, "none", false)
        .unwrap()
        .with_driver(true)
}
/// One stream at `policy`, whose RTSS is missing.
fn stream(policy: &Policy) -> State {
    State {
        users: 1,
        active: "none".into(),
        policy: Some(policy.clone()),
        ..State::default()
    }
}
fn holds_60(own: bool) -> Option<(u32, Standing)> {
    Some((60, Standing::Holds { fps: 60, own }))
}

#[test]
fn the_driver_is_asked_only_while_rtss_does_not_hold() {
    let automatic = policy("", 59_940);
    let mut state = stream(&automatic);
    assert_eq!(wanted(&state), Some(60));
    // RTSS did not take the cap and has the user's values back.
    state.message = "RTSS did not answer".into();
    assert_eq!(wanted(&state), Some(60));
    // It may still hold it: one limiter, not two.
    state.active = "rtss".into();
    assert_eq!(wanted(&state), None);
    state.active = "none".into();
    state.message.clear();
    state.pending_sign_in = Some(PendingSignIn::new(
        r"C:\RTSS".into(),
        automatic.clone(),
        false,
        false,
        1,
    ));
    assert_eq!(wanted(&state), None);
    state.pending_sign_in = None;
    state.users = 0;
    assert_eq!(wanted(&state), None, "the last stream has ended");
}

#[test]
fn a_second_stream_shares_the_first_ones_limit() {
    let first = policy("", 60_000);
    let mut state = stream(&first);
    state.users = 2;
    state.shared = true;
    state.driver = holds_60(false);
    assert_eq!(wanted(&state), Some(60));
    assert_eq!(warning_for_state(&state, &first, false), None);
    let second = policy("", 120_000);
    let warning = warning_for_state(&state, &second, false).unwrap();
    assert!(
        warning.contains("Another stream owns the frame limiter at 60 fps"),
        "{warning}"
    );
}

#[test]
fn a_report_counts_only_for_the_limit_that_is_wanted() {
    let mut state = stream(&policy("", 120_000));
    state.driver = holds_60(false);
    assert_eq!(standing(&state), None);
    state.driver = Some((
        120,
        Standing::Holds {
            fps: 120,
            own: false,
        },
    ));
    assert!(holds(&state));
}

#[test]
fn a_limit_the_driver_holds_is_no_warning_and_a_refused_one_is() {
    let asked = policy("frame_limiter_enable=always", 60_000);
    let mut state = stream(&asked);
    assert_eq!(
        warning_for_state(&state, &asked, true),
        None,
        "still under way"
    );
    state.driver = holds_60(false);
    assert_eq!(warning_for_state(&state, &asked, true), None);
    state.message = "RTSS did not answer".into();
    assert_eq!(warning_for_state(&state, &asked, true), None);
    state.driver = Some((
        60,
        Standing::Failed("the driver settings are locked".into()),
    ));
    let warning = warning_for_state(&state, &asked, true).unwrap();
    assert!(
        warning.contains("RTSS did not answer") && warning.contains("locked"),
        "{warning}"
    );
    // Without the driver the text is the one it always was.
    assert!(limiter_warning(true, true, "none", "", (None, None)).is_some());
}

#[test]
fn the_console_hears_which_limiter_holds_and_why() {
    let automatic = policy("", 60_000);
    let mut state = stream(&automatic);
    assert_eq!(held_in(&state, &automatic), Held::none(""));
    state.driver = holds_60(false);
    let by_driver = |why| Held::by("nvidia", Rate(60_000), why);
    assert_eq!(held_in(&state, &automatic), by_driver("rtss_missing"));
    state.message = "RTSS did not answer".into();
    assert_eq!(held_in(&state, &automatic), by_driver("rtss_failed"));
    state.driver = Some((60, Standing::Holds { fps: 50, own: true }));
    assert_eq!(
        held_in(&state, &automatic),
        Held::by("nvidia", Rate(50_000), "own_limit")
    );
    state.driver = Some((60, Standing::Holds { fps: 0, own: true }));
    assert_eq!(held_in(&state, &automatic), Held::none("own_limit"));
    state.driver = Some((60, Standing::Failed("locked".into())));
    assert_eq!(held_in(&state, &automatic), Held::none("driver_failed"));
    state.active = "rtss".into();
    state.rate = Some(Rate(59_940));
    assert_eq!(
        held_in(&state, &automatic),
        Held::by("rtss", Rate(59_940), "")
    );
    // It holds nothing: a fault only where a limit is asked for. On a monitor none is any more
    // once Lossless Scaling is switched off in mid-stream.
    state.rate = None;
    assert_eq!(held_in(&state, &automatic), Held::none("rtss_failed"));
    let config = Config::parse("").unwrap();
    let monitor = Policy::resolve(&config, Rate(60_000), false, "none", false).unwrap();
    assert_eq!(held_in(&state, &monitor), Held::none(""));
    // No RTSS and another maker's card.
    let left = policy("", 60_000)
        .with_driver(false)
        .with_provider_available(false);
    let state = stream(&left);
    assert_eq!(held_in(&state, &left), Held::none("not_available"));
}

static CHANGED: AtomicUsize = AtomicUsize::new(0);
/// A driver that only counts how often it was woken, for the tests over the process's own state.
fn counting_driver() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    set_driver(Driver {
        usable: Box::new(|| true),
        changed: Box::new(|| {
            CHANGED.fetch_add(1, Ordering::SeqCst);
        }),
    });
    CHANGED.store(0, Ordering::SeqCst);
    alone
}

#[test]
fn the_driver_stays_out_while_rtss_takes_the_cap() {
    let _alone = counting_driver();
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("RTSS");
    std::fs::create_dir(&root).unwrap();
    for file in ["RTSS.exe", "RTSSHooks64.dll"] {
        std::fs::write(root.join(file), []).unwrap();
    }
    let config = Config::parse(&format!("rtss_install_path={}", root.display())).unwrap();
    let asked = policy("frame_limiter_enable=always", 59_940);
    let by_rtss = Held::by("rtss", Rate(59_940), "");
    for taken in [true, false] {
        // What a game that starts now, the console and Stream Details find.
        let under_way = || {
            assert_eq!(driver_wanted(), None);
            let began = std::time::Instant::now();
            settle_driver(Duration::from_secs(20));
            assert!(began.elapsed() < Duration::from_secs(10));
            assert_eq!(held(&asked), by_rtss);
            assert_eq!(super::super::status(&config)["active_provider"], "rtss");
            assert_eq!(super::super::current_warning(&asked, true), None);
            assert_eq!(CHANGED.load(Ordering::SeqCst), 0);
        };
        super::super::Lease::acquire_with(
            directory.path(),
            &config,
            &asked,
            under_way,
            state(),
            |_, _, _, _, _| {
                under_way();
                anyhow::ensure!(taken, "RTSS did not answer");
                Ok(vec![])
            },
            || {},
        )
        .unwrap();
        if taken {
            assert_eq!(driver_wanted(), None);
            assert_eq!(held(&asked), by_rtss);
            assert_eq!(CHANGED.load(Ordering::SeqCst), 0);
        } else {
            // Only now it is the driver's turn.
            assert_eq!(driver_wanted(), Some(60));
            assert_eq!(CHANGED.load(Ordering::SeqCst), 1);
        }
        let mut state = state().lock().unwrap();
        *state = State::default();
        sync(&state);
    }
}

#[test]
fn a_games_start_stops_waiting_once_the_driver_is_not_wanted() {
    let _alone = counting_driver();
    let asked = stream(&policy("", 60_000));
    sync(&asked);
    *state().lock().unwrap() = asked;
    let start = std::thread::spawn(|| {
        let began = std::time::Instant::now();
        settle_driver(Duration::from_secs(20));
        began.elapsed()
    });
    std::thread::sleep(Duration::from_millis(50));
    {
        let mut state = state().lock().unwrap();
        *state = State::default();
        sync(&state);
    }
    assert!(start.join().unwrap() < Duration::from_secs(10));
    assert!(!SLOW.load(Ordering::Acquire), "the driver was not slow");
}

/// The whole way over the process's own state: a lease asks, the host reports, a game's start
/// waits no longer than for that.
#[test]
fn a_lease_asks_the_driver_and_a_games_start_waits_for_it() {
    let _alone = counting_driver();
    assert!(driver_usable());
    let directory = tempfile::tempdir().unwrap();
    // A folder without RTSS.
    let config = Config::parse(&format!(
        "rtss_install_path={}",
        directory.path().join("none").display()
    ))
    .unwrap();
    let automatic = policy("", 60_000);
    let lease = super::super::Lease::acquire(directory.path(), &config, &automatic).unwrap();
    assert_eq!(driver_wanted(), Some(60));
    assert_eq!(CHANGED.load(Ordering::SeqCst), 1);
    assert_eq!(super::super::active_rate(), None);

    let answer = std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(50));
        report_driver(
            60,
            Standing::Holds {
                fps: 60,
                own: false,
            },
        );
    });
    let started = std::time::Instant::now();
    settle_driver(Duration::from_secs(20));
    assert!(started.elapsed() < Duration::from_secs(10));
    answer.join().unwrap();
    assert_eq!(super::super::active_rate(), Some(Rate(60_000)));
    assert_eq!(super::super::status(&config)["active_provider"], "nvidia");

    // The stream's rate goes up while it runs.
    super::super::retarget_rate(&config, &policy("", 120_000), || {});
    assert_eq!(driver_wanted(), Some(120));
    assert_eq!(super::super::active_rate(), None);
    // The driver does not answer: one start waits, the next no longer.
    settle_driver(Duration::from_millis(20));
    let started = std::time::Instant::now();
    settle_driver(Duration::from_secs(20));
    assert!(started.elapsed() < Duration::from_secs(10));

    drop(lease);
    assert_eq!(driver_wanted(), None);
    assert_eq!(CHANGED.load(Ordering::SeqCst), 3);
}
