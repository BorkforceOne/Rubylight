//! A stream whose graphics card stops answering: its encoder is left alone, and goes on, is
//! replaced or ends with the stream, whichever the card does next.

use super::*;
use crate::{
    stall_watch::{self, gpu::fake::Rig},
    stream::video::{CARD_HUNG_END, ShownDisplay, end_on_hung_card},
};
use butterpollo_media_policy::display_swap_chain::Event;
use std::{ops::Range, sync::Mutex};

/// A stream and its card on one clock, in milliseconds. The card hangs in `hangs` and is reset at
/// `reset`.
struct Hang {
    stream: Stream,
    rig: Rig,
    start: Instant,
    /// What the stream reported of the virtual display it shows.
    reports: Arc<Mutex<Vec<(u64, Event)>>>,
}
impl Hang {
    /// Its first encoder takes this many pictures, which tells it from one made later.
    const FIRST: Option<usize> = Some(3);
    const DISPLAY: u64 = 10;

    fn new(hangs: impl IntoIterator<Item = Range<u64>>, reset: Option<u64>) -> Result<Self> {
        let mut stream = Stream::new()?;
        let session = Arc::downgrade(&stream.session);
        let reports = Arc::new(Mutex::new(Vec::new()));
        let told = reports.clone();
        let shown = ShownDisplay::new(move |display, event| {
            told.lock().unwrap().push((display, event));
        });
        shown.follow(Some(Self::DISPLAY));
        stream.recovery.shown = Arc::new(shown);
        let hung = stream.recovery.shown.clone();
        let rig = Rig::new(hangs, reset, move || {
            if let Some(session) = session.upgrade() {
                end_on_hung_card(&session, &hung);
            }
        });
        stream.recovery.progress = Some(stall_watch::register(
            "session",
            "fixture",
            Some(rig.probe.clone()),
        ));
        stream.encoder.as_mut().unwrap().limit = Self::FIRST;
        Ok(Self {
            stream,
            rig,
            start: Instant::now(),
            reports,
        })
    }
    fn at(&self, ms: u64) -> Instant {
        self.start + Duration::from_millis(ms)
    }
    /// The card, the stall watch and the stream's thread run up to `ms`.
    fn run_to(&mut self, ms: u64) -> Result<()> {
        while self.rig.now() < ms {
            self.rig.run_to(self.rig.now() + 10);
            self.stream.step(self.at(self.rig.now()))?;
        }
        Ok(())
    }
    /// The encoder returns nothing from now until `ms`.
    fn encoder_stops_until(&self, ms: u64) -> Result<()> {
        self.stream.inject(Some(ms - self.rig.now()))
    }
    fn first_encoder(&self) -> bool {
        self.stream
            .encoder
            .as_ref()
            .is_some_and(|encoder| encoder.limit == Self::FIRST)
    }
    fn keyframes_asked(&self) -> u32 {
        self.stream
            .session
            .stats
            .idr_requests
            .load(Ordering::Relaxed) as u32
    }
    /// Each report counts against the display that is shown, and no other.
    fn reported(&self) -> Vec<Event> {
        let reports = self.reports.lock().unwrap();
        assert!(reports.iter().all(|(display, _)| *display == Self::DISPLAY));
        reports.iter().map(|(_, event)| *event).collect()
    }
    fn warned(&self) -> bool {
        !self.stream.session.launch.warnings.snapshot().is_empty()
    }
}

#[test]
fn a_card_that_never_answers_ends_the_stream_and_its_encoder_is_never_touched() -> Result<()> {
    let mut hang = Hang::new(Some(1_000..u64::MAX), None)?;
    hang.run_to(1_400)?;
    // As in every hang seen so far, the encoder works on for a moment.
    hang.stream.inject(None)?;
    hang.run_to(15_800)?;
    assert!(hang.first_encoder(), "closing it would wait in the driver");
    assert!(hang.stream.recovery.held.is_some());
    assert!(
        hang.stream.waits.is_empty(),
        "no encoder stall was repaired"
    );
    assert!(!hang.stream.session.stopping());
    assert_eq!(hang.reported(), [Event::EncoderStopped], "while it waits");
    hang.run_to(16_300)?;
    assert!(hang.stream.session.failed());
    assert_eq!(
        hang.stream.session.failure().as_deref(),
        Some(CARD_HUNG_END)
    );
    // What every client has always understood as a failure on the PC.
    assert_eq!(hang.stream.session.termination_reason(), 0x8000_4005);
    let warnings = hang.stream.session.launch.warnings.snapshot();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].code, "stream_failure");
    assert!(warnings[0].message.contains(CARD_HUNG_END));
    assert!(hang.first_encoder());
    Ok(())
}

#[test]
fn a_stream_kept_in_the_driver_is_ended_as_well() -> Result<()> {
    let mut hang = Hang::new(Some(1_000..u64::MAX), None)?;
    hang.run_to(1_500)?;
    // From here on neither the stream's thread nor the probe's returns from the driver.
    hang.rig.keep_probe();
    hang.rig.run_to(15_800);
    assert!(!hang.stream.session.stopping());
    assert_eq!(hang.reported(), [], "the stream's thread got to nothing");
    hang.rig.run_to(16_300);
    assert_eq!(hang.reported(), [Event::EncoderStopped]);
    assert_eq!(
        hang.stream.session.failure().as_deref(),
        Some(CARD_HUNG_END)
    );
    Ok(())
}

#[test]
fn a_stream_that_is_ending_already_keeps_its_own_reason() -> Result<()> {
    let mut hang = Hang::new(Some(1_000..u64::MAX), None)?;
    hang.run_to(5_000)?;
    hang.stream.session.stop();
    hang.rig.run_to(20_000);
    assert!(!hang.stream.session.failed());
    assert_eq!(hang.stream.session.termination_reason(), 0x8003_0023);
    assert!(!hang.warned());
    Ok(())
}

#[test]
fn a_card_that_answers_after_ten_seconds_gets_its_stream_back_on_the_same_encoder() -> Result<()> {
    let mut hang = Hang::new([1_000..11_000, 14_000..24_000], None)?;
    for (begin, over) in [(1_000, 11_000), (14_000, 24_000)] {
        hang.run_to(begin + 400)?;
        hang.encoder_stops_until(over)?;
        let sent = hang.stream.sent.len();
        hang.run_to(over - 100)?;
        assert_eq!(hang.stream.sent.len(), sent);
        assert!(hang.stream.recovery.held.is_some(), "{begin}");
        hang.run_to(over + 150)?;
        assert!(hang.stream.recovery.held.is_none(), "{begin}");
        assert!(hang.stream.sent.len() > sent, "the picture moves again");
        hang.run_to(over + 2_000)?;
        assert!(hang.first_encoder(), "{begin}");
    }
    assert!(hang.stream.waits.is_empty());
    assert_eq!(hang.keyframes_asked(), 0);
    assert!(!hang.warned() && !hang.stream.session.stopping());
    Ok(())
}

#[test]
fn an_encoder_that_stays_away_after_the_card_answers_is_replaced_as_ever() -> Result<()> {
    let mut hang = Hang::new(Some(1_000..5_000), None)?;
    hang.run_to(1_400)?;
    hang.stream.inject(None)?;
    hang.run_to(5_000)?;
    assert!(hang.first_encoder());
    // It has the time of any stopped encoder, from the card's answer on.
    hang.run_to(5_200)?;
    assert!(hang.first_encoder());
    hang.run_to(5_500)?;
    assert!(!hang.first_encoder());
    assert_eq!(hang.stream.waits[0], Duration::from_millis(250));
    assert!(hang.warned());
    Ok(())
}

#[test]
fn an_encoder_held_on_an_error_has_its_whole_time_once_the_card_answers() -> Result<()> {
    let mut hang = Hang::new(Some(1_000..5_000), None)?;
    hang.run_to(1_400)?;
    hang.stream.inject(None)?;
    hang.run_to(1_600)?;
    hang.stream.encoder.as_mut().unwrap().poll_failure = true;
    hang.run_to(1_620)?;
    assert!(hang.stream.recovery.held.is_some());
    assert!(hang.stream.recovery.full_backlog.is_some());
    hang.stream.encoder.as_mut().unwrap().poll_failure = false;
    hang.run_to(5_150)?;
    assert!(hang.stream.recovery.held.is_none());
    assert!(
        hang.first_encoder(),
        "the time the card was silent is not the encoder's"
    );
    Ok(())
}

#[test]
fn a_card_that_stops_within_a_conversion_holds_the_encoder_from_the_start() -> Result<()> {
    let mut hang = Hang::new(Some(1_000..u64::MAX), None)?;
    hang.run_to(1_000)?;
    hang.stream.encoder.as_mut().unwrap().input_pending = true;
    hang.stream.inject(None)?;
    hang.run_to(12_000)?;
    assert!(hang.first_encoder());
    assert!(hang.stream.waits.is_empty());
    Ok(())
}

#[test]
fn an_encoder_that_stops_alone_is_replaced_after_250_ms_as_before() -> Result<()> {
    let mut hang = Hang::new([], None)?;
    hang.run_to(1_000)?;
    hang.encoder_stops_until(1_350)?;
    hang.run_to(2_000)?;
    assert!(!hang.first_encoder());
    assert_eq!(hang.stream.waits, [Duration::from_millis(250)]);
    assert_eq!(hang.keyframes_asked(), 1);
    assert!(hang.stream.recovery.held.is_none());
    assert_eq!(hang.reported(), [], "one stop says nothing");
    Ok(())
}

#[test]
fn a_device_lost_at_once_or_during_the_wait_is_recovered_without_waiting_longer() -> Result<()> {
    let loss = DeviceLost(0x887a0006_u32 as i32);
    for reset in [1_000, 11_000] {
        let mut hang = Hang::new(Some(1_000..u64::MAX), Some(reset))?;
        hang.run_to(1_000)?;
        hang.stream.inject(None)?;
        hang.stream.encoder.as_mut().unwrap().input_pending = true;
        hang.run_to(reset)?;
        hang.stream.encoder.as_mut().unwrap().removed = Some(loss);
        let mut lost = None;
        for ms in (reset..reset + 500).step_by(10) {
            hang.run_to(ms)?;
            if let Some(found) = hang.stream.recovery.take_device_loss() {
                lost = Some((ms, found));
                break;
            }
        }
        let (at, found) = lost.expect("the session learns of the reset");
        assert_eq!(found, loss);
        assert_eq!(hang.reported().last(), Some(&Event::DeviceLost));
        // The probe finds it first, or the stream does: at the latest when its stall is up.
        assert!(at <= reset + 300, "{at}");
        assert!(hang.first_encoder(), "capture is told before it is closed");
        assert!(hang.stream.recovery.held.is_none());
        assert!(!hang.rig.cards.hung());
        assert!(!hang.stream.session.stopping());
    }
    Ok(())
}

#[test]
fn a_removed_device_ends_the_wait_even_while_the_probe_is_kept_in_the_driver() -> Result<()> {
    let loss = DeviceLost(0x887a0006_u32 as i32);
    let mut hang = Hang::new(Some(1_000..u64::MAX), Some(11_000))?;
    hang.run_to(1_400)?;
    hang.stream.inject(None)?;
    hang.rig.keep_probe();
    hang.run_to(11_000)?;
    assert!(hang.stream.recovery.held.is_some());
    hang.stream.encoder.as_mut().unwrap().removed = Some(loss);
    hang.run_to(11_010)?;
    assert_eq!(hang.stream.recovery.take_device_loss(), Some(loss));
    assert!(hang.stream.recovery.held.is_none());
    assert!(!hang.rig.cards.hung(), "the next start is let through");
    hang.rig.run_to(60_000);
    assert!(!hang.stream.session.stopping());
    Ok(())
}

#[test]
fn an_encoder_that_reports_errors_or_is_to_be_made_anew_waits_for_the_card() -> Result<()> {
    let warnings = butterpollo_session::session::Warnings::default();
    let mut hang = Hang::new(Some(1_000..5_000), None)?;
    hang.run_to(2_000)?;
    let at = hang.at(2_000);
    hang.stream.encoder.as_mut().unwrap().poll_failure = true;
    let recovery = &mut hang.stream.recovery;
    assert!(
        recovery
            .collect(&mut hang.stream.encoder, &warnings, || at)?
            .is_empty()
    );
    assert!(hang.stream.encoder.is_some());
    assert!(
        recovery.failing.is_none(),
        "the card's wait is not a failure"
    );
    // Nor is a missing one made on a card that answers nothing.
    hang.stream.encoder = None;
    hang.run_to(4_900)?;
    assert!(hang.stream.encoder.is_none());
    hang.run_to(5_200)?;
    assert!(hang.stream.encoder.is_some());
    assert!(warnings.snapshot().is_empty());
    Ok(())
}

#[test]
fn every_way_to_a_new_encoder_asks_for_the_card_before_it_closes_the_old_one() {
    let rebuild = include_str!("../video/run/rebuild.rs").replace("\r\n", "\n");
    let body = &rebuild[rebuild
        .find("pub(super) fn rebuild_encoder_now(")
        .expect("rebuild_encoder_now in rebuild.rs")..];
    let waits = body.find("recovery.waits_for_card(").expect("the wait");
    for work in ["*encoder = None;", "take_compute_fell_back()"] {
        assert!(waits < body.find(work).expect(work), "{work}");
    }
    let run = include_str!("../video/run.rs").replace("\r\n", "\n");
    let releases: Vec<_> = run
        .match_indices("                release_capture_resources(\n")
        .collect();
    assert_eq!(releases.len(), 2);
    for (at, _) in releases {
        assert!(
            run[..at]
                .trim_end()
                .ends_with("timer.until(Instant::now() + HELD_WAIT);\n                    continue;\n                }"),
            "a capture that opens again waits as well"
        );
    }
}

#[test]
fn the_stream_follows_the_display_of_every_picture_it_takes() {
    let run = include_str!("../video/run.rs").replace("\r\n", "\n");
    let at = |part: &str| run.find(part).expect(part);
    let taken = at("pair_waited_capture(latest, image)?");
    let follows = at("recovery.shown.follow(raw_image.copied_from);");
    assert!(taken < follows && follows < at("rebuild_encoder = true;"));
}
