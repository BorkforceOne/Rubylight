//! A card that never answers, one that answers late, one that is reset, and a second hang.
use super::{fake::Rig, *};
use std::sync::atomic::AtomicUsize;

fn counted() -> (Arc<AtomicUsize>, impl Fn() + Send + Sync + 'static) {
    let ends = Arc::new(AtomicUsize::new(0));
    let count = ends.clone();
    (ends, move || {
        count.fetch_add(1, Ordering::Relaxed);
    })
}

#[test]
fn a_card_that_never_answers_is_silent_then_hung_then_ends_its_stream_once() {
    let (ends, end) = counted();
    let mut rig = Rig::new(Some(1_000..u64::MAX), None, end);
    rig.run_to(1_000);
    assert!(rig.issued() > 5, "a card that answers is asked again");
    rig.run_to(1_450);
    assert!(!rig.probe.silent());
    rig.run_to(1_750);
    assert!(rig.probe.silent());
    assert!(!rig.cards.hung(), "busy for half a second is not hung");
    rig.run_to(3_250);
    assert!(rig.cards.hung());
    let issued = rig.issued();
    rig.run_to(15_900);
    assert_eq!(ends.load(Ordering::Relaxed), 0);
    rig.run_to(16_250);
    assert_eq!(ends.load(Ordering::Relaxed), 1);
    rig.run_to(60_000);
    assert_eq!(ends.load(Ordering::Relaxed), 1);
    assert_eq!(rig.issued(), issued, "a silent card is asked nothing new");
    assert_eq!(rig.anew, 1, "but once on a new device before the end");
}

#[test]
fn a_card_that_answers_after_ten_seconds_keeps_its_stream_and_a_second_hang_counts_anew() {
    let (ends, end) = counted();
    let mut rig = Rig::new([1_000..11_000, 14_000..24_000, 40_000..u64::MAX], None, end);
    for (hang, over) in [(1_000, 11_000), (14_000, 24_000)] {
        rig.run_to(over - 50);
        assert!(rig.probe.silent() && rig.cards.hung(), "{hang}");
        rig.run_to(over + 100);
        assert!(!rig.probe.silent() && !rig.cards.hung(), "{hang}");
        assert_eq!(ends.load(Ordering::Relaxed), 0, "{hang}");
        assert_eq!(rig.anew, 0, "{hang}");
    }
    rig.run_to(54_900);
    assert_eq!(ends.load(Ordering::Relaxed), 0);
    rig.run_to(55_250);
    assert_eq!(ends.load(Ordering::Relaxed), 1);
}

#[test]
fn a_reset_ends_the_silence_and_the_next_device_is_asked_again() {
    let (ends, end) = counted();
    let mut rig = Rig::new(Some(1_000..u64::MAX), Some(4_000), end);
    rig.run_to(3_900);
    assert!(rig.cards.hung());
    rig.run_to(4_100);
    assert!(!rig.probe.silent() && !rig.cards.hung());
    rig.run_to(60_000);
    assert_eq!(ends.load(Ordering::Relaxed), 0, "Windows reset the card");
    // The stream has its next encoder: only now a new device is asked for.
    assert!(rig.card.gone.load(Ordering::Acquire));
    rig.probe.follow((u32::MAX, i32::MAX));
    let next = locked(&rig.probe.card).as_ref().unwrap().1.clone();
    assert!(!Arc::ptr_eq(&next, &rig.card));
    assert!(rig.card.over.load(Ordering::Acquire));
}

#[test]
fn a_card_lost_at_once_is_never_silent() {
    let (ends, end) = counted();
    let mut rig = Rig::new(Some(500..u64::MAX), Some(500), end);
    rig.run_to(30_000);
    assert!(!rig.probe.silent() && !rig.cards.hung());
    assert_eq!(ends.load(Ordering::Relaxed), 0);
}

#[test]
fn a_probe_kept_in_the_driver_still_counts_until_the_stream_learns_of_the_reset() {
    let (ends, end) = counted();
    let mut rig = Rig::new(Some(1_000..u64::MAX), Some(8_000), end);
    rig.run_to(1_200);
    rig.keep_probe();
    rig.run_to(9_000);
    assert!(rig.probe.silent() && rig.cards.hung());
    rig.probe.lost();
    assert!(!rig.probe.silent() && !rig.cards.hung());
    rig.run_to(60_000);
    assert_eq!(ends.load(Ordering::Relaxed), 0);
}

/// The card has come back, but the probe's thread has not. New pictures keep the stream, and once
/// the desktop stands still, the answers on new devices do.
#[test]
fn a_stream_whose_probe_never_returns_goes_on_with_and_without_new_pictures() {
    let (ends, end) = counted();
    let mut rig = Rig::new([1_000..5_000, 60_000..u64::MAX], None, end);
    rig.run_to(1_200);
    rig.keep_probe();
    rig.run_to(5_000);
    assert!(rig.cards.hung());
    for ms in (5_100..20_000).step_by(100) {
        rig.picture();
        rig.run_to(ms);
        assert!(!rig.probe.silent() && !rig.cards.hung(), "{ms}");
    }
    assert_eq!(rig.anew, 0, "a picture is an answer");
    rig.run_to(50_000);
    assert_eq!(rig.anew, 2);
    assert_eq!(ends.load(Ordering::Relaxed), 0, "the card is well");
    // The next hang is for good, and no new device answers either.
    rig.run_to(70_000);
    assert_eq!(ends.load(Ordering::Relaxed), 0);
    rig.run_to(76_000);
    assert_eq!(ends.load(Ordering::Relaxed), 1);
}

#[test]
fn before_a_stream_ends_nobody_waits_and_only_an_answer_counts() {
    let cards = Cards::default();
    let hung = cards.silent_card(CARD_ASKED_ANEW);
    hung._card.asked_anew.store(0, Ordering::Release);
    let until = |done: &dyn Fn() -> bool| {
        let end = std::time::Instant::now() + Duration::from_secs(5);
        while !done() {
            assert!(std::time::Instant::now() < end);
            thread::sleep(Duration::from_millis(5));
        }
    };
    hung._card
        .ask_before_end(|_| -> Result<Anew> { anyhow::bail!("DXGI_ERROR_DEVICE_HUNG") });
    until(&|| Arc::strong_count(&hung._card) == 1);
    assert!(cards.hung(), "no device is no answer");
    let began = std::time::Instant::now();
    hung._card.ask_before_end(|_| Ok(Anew(false)));
    assert!(began.elapsed() < ANEW_WAIT);
    assert!(cards.hung());
    let asked = hung._card.asked_anew.load(Ordering::Acquire);
    assert_eq!(asked, 0, "the next start may still ask for itself");
    // Also while another question is still open: that one may be kept in the driver as well.
    hung._card.ask_before_end(|_| Ok(Anew(true)));
    until(&|| !cards.hung());
}

#[test]
fn a_hang_outlives_its_stream_until_the_card_answers() {
    let (ends, end) = counted();
    let mut rig = Rig::new(Some(1_000..30_000), None, end);
    rig.run_to(5_000);
    let probe = std::mem::replace(
        &mut rig.probe,
        GpuProbe::new(&Cards::default(), "next", || ()),
    );
    drop(probe);
    rig.run_to(29_900);
    assert!(rig.cards.hung(), "the next start still finds the card hung");
    assert_eq!(
        ends.load(Ordering::Relaxed),
        0,
        "no stream is left to be ended"
    );
    rig.run_to(30_100);
    assert!(!rig.cards.hung());
    let issued = rig.issued();
    rig.run_to(31_000);
    assert_eq!(rig.issued(), issued, "nobody asks for this stream again");
}

/// A new device's query that answers at once, or never.
struct Anew(bool);
impl Query for Anew {
    fn issue(&self) {}
    fn done(&self) -> Result<bool> {
        Ok(self.0)
    }
}

/// The card has come back, but the probe's thread has not: it may be kept in the driver for good.
#[test]
fn an_answer_on_a_new_device_ends_the_hang_of_a_probe_that_never_returns() {
    let (ends, end) = counted();
    let mut rig = Rig::new(Some(1_000..u64::MAX), None, end);
    rig.run_to(1_200);
    rig.keep_probe();
    rig.run_to(5_000);
    assert!(rig.cards.hung());
    // Its stream runs: the card is well now, and is still watched.
    rig.card.ask_anew(|gpu| {
        assert_eq!(gpu, (1, 0));
        Ok(Anew(true))
    });
    assert!(!rig.probe.silent() && !rig.cards.hung());
    assert!(!rig.card.gone.load(Ordering::Acquire));
    // Its stream has ended: nobody waits for that thread any longer.
    let card = rig.card.clone();
    card.silent_ms.store(5_000, Ordering::Release);
    card.over.store(true, Ordering::Release);
    assert!(rig.cards.hung());
    card.ask_anew(|_| Ok(Anew(true)));
    assert!(card.gone.load(Ordering::Acquire));
    // Should that thread return after all, it asks nothing more and lets go of its device.
    let mut asking = Asking {
        card: &card,
        query: Anew(false),
        reported: false,
    };
    assert_eq!(asking.pass(now), None);
    rig.run_to(60_000);
    assert!(!rig.cards.hung());
    assert_eq!(ends.load(Ordering::Relaxed), 0);
}

#[test]
fn no_card_and_no_device_are_answers_too() {
    let cards = Cards::default();
    let hung = cards.silent_card(CARD_HUNG);
    hung._card.asked_anew.store(0, Ordering::Release);
    hung._card
        .ask_anew(|_| -> Result<Anew> { anyhow::bail!("DXGI_ERROR_NOT_FOUND") });
    assert!(!cards.hung(), "the start says what is wrong");
}

#[test]
fn a_card_that_stays_silent_is_asked_anew_once_and_waited_for_a_second() {
    let cards = Cards::default();
    let hung = cards.silent_card(CARD_HUNG);
    hung._card.asked_anew.store(0, Ordering::Release);
    let (devices, made) = counted();
    let made = Arc::new(made);
    let began = std::time::Instant::now();
    for _ in 0..3 {
        let made = made.clone();
        hung._card.ask_anew(move |_| {
            made();
            Ok(Anew(false))
        });
    }
    assert!(began.elapsed() >= ANEW_WAIT);
    assert!(
        began.elapsed() < ANEW_WAIT * 2,
        "only the first is waited for"
    );
    assert_eq!(devices.load(Ordering::Relaxed), 1);
    assert!(cards.hung());
    // The old query's answer ends the new question as well.
    hung._card.silent_ms.store(0, Ordering::Release);
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while hung._card.asked_anew.load(Ordering::Acquire) != 0 {
        assert!(std::time::Instant::now() < until);
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_second_stream_on_another_card_is_told_apart() {
    let cards = Cards::default();
    assert!(!cards.hung());
    let busy = cards.silent_card(CARD_SILENT);
    assert!(!cards.hung());
    let hung = cards.silent_card(CARD_HUNG);
    assert!(cards.hung());
    drop(hung);
    assert!(!cards.hung());
    drop(busy);
}

/// The stall watch reads a stream's card while it holds its lists, also while that stream starts.
#[test]
fn a_stream_never_waits_for_the_stall_watch_with_its_card_held() {
    let cards = Cards::default();
    let probe = GpuProbe::new(&cards, "fixture", || ());
    let lists = super::super::watched().lists.lock().unwrap();
    let starting = probe.clone();
    let start = std::thread::spawn(move || starting.follow((0, 0)));
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while locked(&cards.0).is_empty() {
        assert!(std::time::Instant::now() < until, "the stream has no card");
        std::thread::sleep(Duration::from_millis(1));
    }
    let (read, state) = mpsc::channel();
    let watch = std::thread::spawn(move || read.send(probe.state()));
    let answered = state.recv_timeout(Duration::from_secs(2)).is_ok();
    drop(lists);
    start.join().unwrap();
    let _ = watch.join();
    assert!(
        answered,
        "the stall watch and the start wait for each other"
    );
}
