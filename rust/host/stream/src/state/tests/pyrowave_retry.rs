//! Unit tests for PyroWave probe retries: after timeouts, crashes, refusals, missing sessions and
//! active streams, and when a device asks.

use crate::state::test_support::Fixture;
use crate::state::{PYROWAVE_AGAIN, PYROWAVE_WARNING};
use butterpollo_config::config::Config;
use butterpollo_win_graphics::codec_probe::{Crashed, Interrupted, SessionNotReady, TimedOut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

const PYROWAVE: u32 = 0x0080_0000;
/// H.264, as a host that has an encoder.
const STANDARD: u32 = 0x1;

fn warning(f: &Fixture) -> Option<String> {
    f.host
        .warnings
        .snapshot()
        .into_iter()
        .find(|warning| warning.code == PYROWAVE_WARNING)
        .map(|warning| warning.message)
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_timeout_is_probed_again_soon_and_then_only_after_a_while() {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    static SECOND_AT: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
    fn probe(_: &Config, _: &dyn Fn() -> bool) -> anyhow::Result<u32> {
        if CALLS.fetch_add(1, Ordering::AcqRel) == 0 {
            return Err(TimedOut.into());
        }
        *SECOND_AT.lock().unwrap() = Some(Instant::now());
        Ok(PYROWAVE)
    }
    let f = Fixture::new();
    let started = Instant::now();
    assert_eq!(f.host.retry_pyrowave_probe(Duration::ZERO, probe), 2);
    assert!(SECOND_AT.lock().unwrap().unwrap() - started >= PYROWAVE_AGAIN);
    assert_ne!(f.host.codecs.load(Ordering::Acquire) & PYROWAVE, 0);
}

/// Nightjar #453: a probe that was refused is tried again when a device
/// asks, and the console says why PyroWave is missing.
#[test]
fn a_device_that_asks_has_a_failed_probe_tried_again_at_once() {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    fn probe(_: &Config, _: &dyn Fn() -> bool) -> anyhow::Result<u32> {
        match CALLS.fetch_add(1, Ordering::AcqRel) {
            0 => anyhow::bail!("the driver says no"),
            _ => Ok(PYROWAVE),
        }
    }
    let f = Fixture::new();
    f.host.codecs.store(STANDARD, Ordering::Release);
    let host = f.host.clone();
    let retry = std::thread::spawn(move || host.retry_pyrowave_probe(Duration::ZERO, probe));
    until("the console says why", || warning(&f).is_some());
    assert!(warning(&f).unwrap().contains("the driver says no"));
    let asked = Instant::now();
    f.host.ask_pyrowave();
    assert_eq!(retry.join().unwrap(), 2);
    // Well before the next try would have come by itself.
    assert!(
        asked.elapsed() < PYROWAVE_AGAIN / 2,
        "{:?}",
        asked.elapsed()
    );
    assert_eq!(warning(&f), None);
    assert_ne!(f.host.codecs.load(Ordering::Acquire) & PYROWAVE, 0);
}

/// No usable mode: however often devices ask, the next check waits for other
/// drivers.
#[test]
fn a_pc_that_cannot_do_it_is_checked_again_only_after_a_driver_change() {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    static DRIVERS: AtomicU32 = AtomicU32::new(0);
    fn probe(_: &Config, _: &dyn Fn() -> bool) -> anyhow::Result<u32> {
        match CALLS.fetch_add(1, Ordering::AcqRel) {
            0 => Ok(0),
            _ => Ok(PYROWAVE),
        }
    }
    let f = Fixture::new();
    f.host.codecs.store(STANDARD, Ordering::Release);
    f.host
        .pyrowave_gate
        .set_drivers(|| DRIVERS.load(Ordering::Acquire).to_string());
    let host = f.host.clone();
    let retry = std::thread::spawn(move || host.retry_pyrowave_probe(Duration::ZERO, probe));
    until("the console says why", || warning(&f).is_some());
    let said = warning(&f).unwrap();
    assert!(said.contains("no usable codec mode"), "{said}");
    assert!(said.contains("graphics driver update"), "{said}");
    let asked = Instant::now();
    while asked.elapsed() < PYROWAVE_AGAIN + Duration::from_millis(500) {
        f.host.ask_pyrowave();
        f.host.stream_asks_pyrowave();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(CALLS.load(Ordering::Acquire), 1);
    DRIVERS.store(1, Ordering::Release);
    f.host.ask_pyrowave();
    assert_eq!(retry.join().unwrap(), 2);
    assert_eq!(warning(&f), None);
}

#[test]
fn nothing_is_probed_while_a_stream_runs() {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    fn probe(_: &Config, _: &dyn Fn() -> bool) -> anyhow::Result<u32> {
        match CALLS.fetch_add(1, Ordering::AcqRel) {
            0 => anyhow::bail!("loading libpyrowave-shared-1.dll"),
            _ => Ok(PYROWAVE),
        }
    }
    let f = Fixture::new();
    let host = f.host.clone();
    let retry = std::thread::spawn(move || host.retry_pyrowave_probe(Duration::ZERO, probe));
    until("the first probe", || CALLS.load(Ordering::Acquire) == 1);
    f.host
        .sessions
        .lock()
        .unwrap()
        .teardown
        .insert("stream".into(), Instant::now());
    f.host.ask_pyrowave();
    std::thread::sleep(PYROWAVE_AGAIN + Duration::from_millis(500));
    assert_eq!(CALLS.load(Ordering::Acquire), 1);
    f.host.sessions.lock().unwrap().teardown.clear();
    assert_eq!(retry.join().unwrap(), 2);
}

/// Issue #94: three crashes, the startup probe's counted, and PyroWave stays
/// off until a restart, whoever asks. One that passes before that offers it.
#[test]
fn three_crashed_workers_end_it_until_a_restart() {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    fn crashes(_: &Config, _: &dyn Fn() -> bool) -> anyhow::Result<u32> {
        CALLS.fetch_add(1, Ordering::AcqRel);
        Err(Crashed::new("exited before replying (0xc0000005)").into())
    }
    let f = Fixture::new();
    f.host.codecs.store(STANDARD, Ordering::Release);
    let config = f.host.config.read().unwrap().clone();
    f.host.pass_pyrowave_probe(&config, 0, true, crashes);
    assert_eq!(f.host.retry_pyrowave_probe(Duration::ZERO, crashes), 2);
    assert_eq!(CALLS.load(Ordering::Acquire), 3);
    assert!(warning(&f).unwrap().contains("crashed 3 times"));
    f.host.ask_pyrowave();
    f.host.pass_pyrowave_probe(&config, 0, true, crashes);
    assert_eq!(f.host.retry_pyrowave_probe(Duration::ZERO, crashes), 0);
    assert_eq!(CALLS.load(Ordering::Acquire), 3);
    assert_eq!(f.host.codecs.load(Ordering::Acquire) & PYROWAVE, 0);

    static SECOND: AtomicU32 = AtomicU32::new(0);
    fn crashes_once(_: &Config, _: &dyn Fn() -> bool) -> anyhow::Result<u32> {
        if SECOND.fetch_add(1, Ordering::AcqRel) == 0 {
            return Err(Crashed::new("exited before replying (0xc0000005)").into());
        }
        Ok(PYROWAVE)
    }
    let f = Fixture::new();
    assert_eq!(f.host.retry_pyrowave_probe(Duration::ZERO, crashes_once), 2);
    assert_ne!(f.host.codecs.load(Ordering::Acquire) & PYROWAVE, 0);
}

#[test]
fn a_session_not_ready_is_probed_until_it_is() {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    fn probe(_: &Config, _: &dyn Fn() -> bool) -> anyhow::Result<u32> {
        if CALLS.fetch_add(1, Ordering::AcqRel) < 2 {
            return Err(SessionNotReady::new("nobody is signed in").into());
        }
        Ok(PYROWAVE)
    }
    let f = Fixture::new();
    assert_eq!(f.host.retry_pyrowave_probe(Duration::ZERO, probe), 3);
    assert_ne!(f.host.codecs.load(Ordering::Acquire) & PYROWAVE, 0);
}

/// Something blocks the helper for good: after the quick retries it is a
/// failed check, so it starts as rarely as the gate allows, however often
/// devices ask, and the console says why.
#[test]
fn a_helper_that_never_starts_is_tried_less_and_less_often() {
    static STARTS: std::sync::Mutex<Vec<Instant>> = std::sync::Mutex::new(Vec::new());
    fn probe(_: &Config, _: &dyn Fn() -> bool) -> anyhow::Result<u32> {
        STARTS.lock().unwrap().push(Instant::now());
        Err(SessionNotReady::new("start optional codec probe: access denied").into())
    }
    let f = Fixture::new();
    f.host.codecs.store(STANDARD, Ordering::Release);
    let path = f.host.directory.join("pyrowave.log");
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::WARN)
        .without_time()
        .with_ansi(false)
        .with_target(false)
        .with_writer(std::sync::Mutex::new(std::fs::File::create(&path).unwrap()))
        .finish();
    let host = f.host.clone();
    let retry = std::thread::spawn(move || {
        crate::test_log::capture_during(subscriber, || {
            host.retry_pyrowave_probe(Duration::ZERO, probe);
        });
    });
    until("the quick retries", || STARTS.lock().unwrap().len() >= 6);
    // The times of the gate are a 300th of the real ones here: 12 s are its hour.
    let failed = Instant::now();
    while failed.elapsed() < PYROWAVE_AGAIN * 6 {
        f.host.ask_pyrowave();
        std::thread::sleep(Duration::from_millis(10));
    }
    f.host.stop.store(true, Ordering::Release);
    retry.join().unwrap();
    let later = STARTS.lock().unwrap().len() - 6;
    assert!((4..=10).contains(&later), "{later} starts in an hour");
    let said = warning(&f).expect("the console says why");
    assert!(said.contains("access denied"), "{said}");
    let log = std::fs::read_to_string(path).unwrap();
    assert_eq!(log.matches("WARN").count(), 1, "{log}");
}

/// Nothing is started on a hung card, and a helper that dies while a card is
/// hung is none of the three crashes.
#[test]
fn a_hung_card_starts_no_probe_and_counts_no_crash() {
    use std::{any::Any, sync::Mutex, sync::OnceLock};
    static CALLS: AtomicU32 = AtomicU32::new(0);
    static CARDS: OnceLock<crate::stall_watch::Cards> = OnceLock::new();
    static HUNG: Mutex<Option<Box<dyn Any + Send>>> = Mutex::new(None);
    fn hang() {
        let card = CARDS.get().unwrap().silent_card(Duration::from_secs(60));
        *HUNG.lock().unwrap() = Some(Box::new(card));
    }
    fn answer() {
        HUNG.lock().unwrap().take();
    }
    fn probe(_: &Config, _: &dyn Fn() -> bool) -> anyhow::Result<u32> {
        // The first two die in the reset that ends a hang.
        if CALLS.fetch_add(1, Ordering::AcqRel) < 2 {
            hang();
        }
        Err(Crashed::new("exited before replying (0xc0000005)").into())
    }
    let f = Fixture::new();
    f.host.codecs.store(STANDARD, Ordering::Release);
    CARDS.set(f.host.cards.clone()).ok().unwrap();
    hang();
    let config = f.host.config.read().unwrap().clone();
    let (_, later) = f.host.pass_pyrowave_probe(&config, 0, true, probe);
    assert!(later.is_some());
    let host = f.host.clone();
    let retry = std::thread::spawn(move || host.retry_pyrowave_probe(Duration::ZERO, probe));
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(CALLS.load(Ordering::Acquire), 0, "started on a hung card");
    answer();
    // The second try comes at once, the third only when the gate says so.
    for (died, wait) in [(1, Duration::from_millis(700)), (2, PYROWAVE_AGAIN * 2)] {
        until("the probe after the hang", || {
            CALLS.load(Ordering::Acquire) == died
        });
        std::thread::sleep(wait);
        assert_eq!(
            CALLS.load(Ordering::Acquire),
            died,
            "started on a hung card"
        );
        answer();
    }
    // Three crashes of its own keep it off, the two in resets not counted.
    assert_eq!(retry.join().unwrap(), 5);
    assert!(warning(&f).unwrap().contains("crashed 3 times"));
}

#[test]
fn a_stream_that_starts_stops_the_probe_until_it_ends() {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    static PROBING: AtomicBool = AtomicBool::new(false);
    fn probe(_: &Config, stop: &dyn Fn() -> bool) -> anyhow::Result<u32> {
        if CALLS.fetch_add(1, Ordering::AcqRel) > 0 {
            return Ok(PYROWAVE);
        }
        PROBING.store(true, Ordering::Release);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !stop() {
            anyhow::ensure!(
                Instant::now() < deadline,
                "the stream did not stop the probe"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        Err(Interrupted.into())
    }
    let f = Fixture::new();
    let host = f.host.clone();
    let retry = std::thread::spawn(move || host.retry_pyrowave_probe(Duration::ZERO, probe));
    until("the probe started", || PROBING.load(Ordering::Acquire));
    f.host
        .sessions
        .lock()
        .unwrap()
        .teardown
        .insert("stream".into(), Instant::now());
    until("the stream stopped the probe", || {
        f.host.optional_probe.try_lock().is_ok()
    });
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        CALLS.load(Ordering::Acquire),
        1,
        "no probe while the stream runs"
    );
    f.host.sessions.lock().unwrap().teardown.clear();
    // The stopped probe was no attempt.
    assert_eq!(retry.join().unwrap(), 1);
    assert_eq!(CALLS.load(Ordering::Acquire), 2);
    assert_ne!(f.host.codecs.load(Ordering::Acquire) & PYROWAVE, 0);
}

/// Streams that stop the probe use up no attempt.
#[test]
fn streams_that_stop_the_probe_use_up_no_attempt() {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    fn probe(_: &Config, _: &dyn Fn() -> bool) -> anyhow::Result<u32> {
        if CALLS.fetch_add(1, Ordering::AcqRel) < 7 {
            return Err(Interrupted.into());
        }
        Ok(PYROWAVE)
    }
    let f = Fixture::new();
    assert_eq!(f.host.retry_pyrowave_probe(Duration::ZERO, probe), 1);
    assert_eq!(CALLS.load(Ordering::Acquire), 8);
    assert_ne!(f.host.codecs.load(Ordering::Acquire) & PYROWAVE, 0);
}

/// A stream that stops a codec pass's PyroWave probe, or starts
/// before it, completes the pass with the PyroWave modes found before
/// and a probe after the stream: the "No video encoder" retry ends
/// and the standard codecs are not probed again.
#[test]
fn a_stream_that_stops_the_pass_probe_keeps_its_modes_and_probes_after() {
    let (flags, retry) = crate::state::pyrowave_pass(Err(Interrupted.into()), PYROWAVE);
    assert_eq!((flags, retry), (PYROWAVE, Some(Duration::from_secs(5))));
    let (flags, retry) = crate::state::pyrowave_pass(Ok(PYROWAVE), 0);
    assert_eq!((flags, retry), (PYROWAVE, None));
    let (flags, retry) = crate::state::pyrowave_pass(Err(TimedOut.into()), PYROWAVE);
    assert_eq!((flags, retry), (0, Some(Duration::from_secs(60))));
    let failed = crate::state::pyrowave_pass(Err(anyhow::anyhow!("no DLL")), PYROWAVE);
    assert_eq!(failed, (0, Some(PYROWAVE_AGAIN)));
}
