//! Tests for the pictures a steady game below the stream's rate gets between its new ones.

use super::session_loop::session_with;
use super::*;
use rubylight_protocol::control::SlowerGames;

type Encodes = Vec<(f64, Option<usize>)>;

fn stream(fps: u32) -> Negotiated {
    Negotiated {
        fps,
        ..Default::default()
    }
}
/// The session with and without the pictures between.
fn both(fps: u32, pacing: Pacing, ready: &[f64], until: f64) -> [Encodes; 2] {
    let stream = stream(fps);
    [true, false].map(|repeats| {
        let still = |start| StillRefresh::new(start, &stream, "", false);
        session_with(still, repeats, &stream, pacing, ready, until)
    })
}
/// `seconds` of pictures `gap(n)` ms apart, each up to `jitter` ms late.
fn game(seconds: f64, jitter: f64, gap: impl Fn(usize) -> f64) -> Vec<f64> {
    let (mut at, mut ready) = (0., vec![]);
    while at < seconds * 1000. {
        ready.push(at + jitter * noise(ready.len(), 3));
        at += gap(ready.len());
    }
    ready
}
fn new_ones(encodes: &Encodes) -> Vec<(f64, usize)> {
    let new = |(at, picture): &(f64, Option<usize>)| picture.map(|picture| (*at, picture));
    encodes.iter().filter_map(new).collect()
}
fn repeats(encodes: &Encodes, from: f64) -> usize {
    let repeat = |(at, picture): &&(f64, Option<usize>)| picture.is_none() && *at >= from;
    encodes.iter().filter(repeat).count()
}
/// No new picture goes out later for the ones between, but for the encode of
/// one that has just begun.
fn assert_new_ones_go_first(name: &str, with: &Encodes, without: &Encodes) {
    let (with, without) = (new_ones(with), new_ones(without));
    assert_eq!(with.len(), without.len(), "{name}");
    for (with, without) in with.iter().zip(&without) {
        assert_eq!(with.1, without.1, "{name}");
        assert!(with.0 - without.0 < 0.5, "{name}: {with:?} {without:?}");
    }
}

#[test]
fn every_beat_of_a_steady_slower_game_brings_a_picture() {
    for (fps, rate) in [
        (60, 30.),
        (60, 29.97),
        (60, 20.),
        (90, 30.),
        (90, 45.),
        (120, 30.),
        (120, 40.),
        (120, 60.),
        (240, 60.),
    ] {
        for pacing in [Pacing::Arrival, Pacing::Grid] {
            let name = format!("{rate} on {fps}, {pacing:?}");
            let ready = game(10., 1.5, |_| 1000. / rate);
            let [with, without] = both(fps, pacing, &ready, 10_000.);
            assert_new_ones_go_first(&name, &with, &without);
            let period = 1000. / f64::from(fps);
            // From 13 pictures on.
            let from = 14. * 1000. / rate;
            let late: Encodes = with.into_iter().filter(|(at, _)| *at > from).collect();
            let share = late.len() as f64 * period / (10_000. - from);
            assert!((0.98..1.01).contains(&share), "{name}: {share}");
            // One repeat is left out every 150 periods, and no two in a row.
            let mut left_out = vec![];
            for pair in late.windows(2) {
                let gap = pair[1].0 - pair[0].0;
                if gap > 1.5 * period {
                    left_out.push(pair[0].0);
                }
                let beats = (gap / period).round().clamp(1., 2.);
                assert!((gap - beats * period).abs() < 3.2, "{name}: {gap} ms");
            }
            let expected = (10_000. - from) / period / 150.;
            assert!(
                (left_out.len() as f64 - expected).abs() < 1.5,
                "{name}: {left_out:?}"
            );
            for pair in left_out.windows(2) {
                let apart = (pair[1] - pair[0]) / period;
                assert!((149.0..155.).contains(&apart), "{name}: {apart} periods");
            }
        }
    }
}

#[test]
fn an_uneven_game_that_keeps_its_average_gets_them_too() {
    // An emulator at 30 fps whose pictures come 25 to 42 ms apart.
    let ready = game(20., 0.3, |n| [25., 41.7, 25., 41.7, 33.3, 33.3][n % 6]);
    let [with, without] = both(60, Pacing::Arrival, &ready, 20_000.);
    assert_new_ones_go_first("uneven", &with, &without);
    let every = repeats(&with, 1000.) as f64 / new_ones(&with).len() as f64;
    assert!(every > 0.9, "{every} a picture");
}

/// How long the pictures of a steady game wait in front of a display that shows
/// one per refresh, all in turn, over the stream's last ten seconds.
fn queued(encodes: &Encodes, refresh: f64) -> f64 {
    let last = encodes.last().unwrap().0;
    let (mut at, mut waits) = (0., vec![]);
    for (sent, _) in encodes {
        // The first refresh after it arrived that no other took.
        at = f64::max(at + 1000. / refresh, *sent);
        if *sent > last - 10_000. {
            waits.push(at - sent);
        }
    }
    waits.iter().sum::<f64>() / waits.len() as f64
}

#[test]
fn a_slightly_slower_display_does_not_fall_behind() {
    for (fps, rate, refresh) in [
        (60, 30., 59.94),
        (60, 20., 59.92),
        (120, 60., 119.88),
        (120, 30., 119.84),
    ] {
        let ready = game(120., 0., |_| 1000. / rate);
        let [with, _] = both(fps, Pacing::Arrival, &ready, 120_000.);
        let wait = queued(&with, refresh);
        assert!(wait < 2., "{rate} on {fps} at {refresh} Hz: {wait} ms");
    }
}

#[test]
fn a_game_off_the_streams_beat_gets_none() {
    for (fps, rate) in [
        (60, 24.),
        (60, 25.),
        (60, 27.),
        (60, 35.),
        (60, 40.),
        (60, 45.),
        (60, 50.),
        (60, 55.),
        (60, 60.),
        (120, 24.),
        (120, 25.),
        (120, 45.),
        (120, 50.),
        (120, 72.),
        (120, 90.),
    ] {
        for refresh in [None, Some(60.), Some(144.)] {
            // As it draws them, or at the next refresh of the PC's display.
            let name = format!("{rate} on {fps}, display {refresh:?}");
            let mut ready = game(20., 0.8, |_| 1000. / rate);
            if let Some(refresh) = refresh.filter(|refresh| *refresh > rate) {
                for (n, at) in ready.iter_mut().enumerate() {
                    *at = (*at * refresh / 1000.).ceil() * 1000. / refresh + 0.3 * noise(n, 7);
                }
            }
            let [with, without] = both(fps, Pacing::Arrival, &ready, 20_000.);
            assert_eq!(with, without, "{name}");
        }
    }
    // Swinging from 40 to 60 fps and back in seven seconds.
    let mut at = 0.;
    let swinging: Vec<f64> = std::iter::from_fn(|| {
        let turn = (at / 7000. * std::f64::consts::TAU).sin();
        at += 1000. / (50. + 10. * turn);
        (at < 30_000.).then_some(at)
    })
    .collect();
    let [with, without] = both(60, Pacing::Arrival, &swinging, 30_000.);
    assert_eq!(with, without);
}

#[test]
fn they_start_and_end_with_the_games_rhythm() {
    // 60, 30, 40, 30 fps and a stop, two seconds each.
    let mut ready: Vec<f64> = vec![];
    for (part, rate) in [60., 30., 40., 30.].into_iter().enumerate() {
        let start = 2000. * part as f64;
        ready.extend(game(2., 0.5, |_| 1000. / rate).iter().map(|at| start + at));
    }
    let [with, without] = both(60, Pacing::Arrival, &ready, 20_000.);
    assert_new_ones_go_first("changing", &with, &without);
    let within =
        |encodes: &Encodes, from: f64, to: f64| repeats(encodes, from) - repeats(encodes, to);
    assert_eq!(within(&with, 0., 2360.), within(&without, 0., 2360.));
    // Known after 11 distances, and over with the fourth new one: 0.1 s in which
    // no new picture waits for a repeat either.
    assert!((45..=48).contains(&within(&with, 2400., 4000.)));
    assert_eq!(within(&with, 4100., 6000.), within(&without, 4100., 6000.));
    assert!(within(&with, 4000., 4100.) <= 4);
    assert!((45..=48).contains(&within(&with, 6400., 8000.)));
    // The stopped picture gets one more on the beat, and is then sharpened as
    // any other: the still desktop after it costs nothing more.
    let last = new_ones(&with).last().unwrap().0;
    let after = |encodes: &Encodes| -> Vec<f64> {
        let after = |(at, _): &&(f64, Option<usize>)| *at > last + 1.;
        encodes
            .iter()
            .filter(after)
            .map(|(at, _)| at - last)
            .collect()
    };
    let (with, without) = (after(&with), after(&without));
    assert!((with[0] - 16.7).abs() < 0.5, "{:?}", &with[..4]);
    assert_eq!(with.len(), without.len() + 1);
    assert!(
        with[1..]
            .iter()
            .zip(&without)
            .all(|(a, b)| (a - b).abs() < 0.5)
    );
}

#[test]
fn a_quiet_desktop_gets_no_more_than_before() {
    // A blinking caret, typing, and a clock.
    for (gap, jitter) in [(530., 1.), (180., 90.), (1000., 0.)] {
        let ready = game(30., jitter, |_| gap);
        let [with, without] = both(60, Pacing::Arrival, &ready, 30_000.);
        assert_eq!(with, without, "every {gap} ms");
    }
}

#[test]
fn a_dropped_picture_and_a_repair_keep_the_rhythm() {
    let start = Instant::now();
    let period = Duration::from_secs_f64(1. / 60.);
    let mut still = StillRefresh::new(start, &stream(60), "", false);
    let mut at = start;
    let due = |still: &mut StillRefresh, now: Instant| {
        still.repeat_steady_games(now, true);
        // To the microsecond: the stream's period is rounded.
        (still.due() - now).as_micros()
    };
    let whole = period.as_micros();
    for _ in 0..13 {
        at += period * 2;
        still.new_picture(at);
    }
    assert_eq!(due(&mut still, at), whole);
    // One picture the game never drew.
    at += period * 4;
    still.new_picture(at);
    assert_eq!(due(&mut still, at), whole);
    // The client asks for a keyframe: the same picture again, which is none of
    // the game's. Close to a beat it takes that one's place.
    still.changed(at + period / 4);
    assert_eq!(due(&mut still, at + period / 4), whole - whole / 4);
    still.changed(at + period * 3 / 4);
    assert!(due(&mut still, at + period * 3 / 4) > whole * 3);
    at += period * 2;
    still.new_picture(at);
    assert_eq!(due(&mut still, at), whole);
    // Another one missing so soon after the first isn't steady any more: only
    // what any picture gets.
    at += period * 4;
    still.new_picture(at);
    at += period * 2;
    still.new_picture(at);
    let steady = due(&mut still, at);
    still.repeat_steady_games(at, false);
    assert_eq!(steady, (still.due() - at).as_micros());
    assert!(steady > whole);
}

#[test]
fn a_turn_the_loop_missed_is_left_out() {
    let start = Instant::now();
    let period = Duration::from_secs_f64(1. / 60.);
    let mut still = StillRefresh::new(start, &stream(60), "", false);
    let mut at = start;
    for _ in 0..13 {
        at += period * 3;
        still.new_picture(at);
    }
    // The encoder was busy: the first turn still counts for half a period, then
    // it is the second one's, and after that nothing comes in the new one's way.
    for (late, turn) in [(1.4, Some(1)), (1.6, Some(2)), (2.4, Some(2)), (2.6, None)] {
        still.repeat_steady_games(at + period.mul_f64(late), true);
        let expected = turn.map_or(at + period * 4, |turn| at + period * turn);
        let off = still.due().max(expected) - still.due().min(expected);
        assert!(off < Duration::from_micros(1), "{late} periods late");
    }
    // One that went out late counts as its own turn's.
    still.repeat_steady_games(at + period.mul_f64(1.3), true);
    still.resent(at + period.mul_f64(1.3));
    still.repeat_steady_games(at + period.mul_f64(1.3), true);
    assert!(still.due() + period / 9 > at + period * 2);
    // While a new rate shows itself, that beat is the only one.
    let mut showing = still.show_rate(at);
    showing.repeat_steady_games(at, true);
    assert_eq!(Some(showing.due()), showing.beat());
}

#[test]
fn the_client_may_change_its_answer_at_any_time() {
    let start = Instant::now();
    let period = Duration::from_secs_f64(1. / 60.);
    let new = || StillRefresh::new(start, &stream(60), "", false);
    let (mut still, mut never) = (new(), new());
    let mut at = start;
    for _ in 0..13 {
        at += period * 2;
        still.new_picture(at);
        never.new_picture(at);
    }
    let off = |a: Instant, b: Instant| a.max(b) - a.min(b);
    let beat = at + period;
    // Between two pictures, each time from the next look on: the rhythm is known
    // either way, and no repeat that was due before still goes out.
    for tenth in 0..9 {
        let now = at + period * tenth / 10;
        still.repeat_steady_games(now, true);
        assert!(off(still.due(), beat) < Duration::from_micros(1));
        still.repeat_steady_games(now, false);
        assert_eq!(still.due(), never.due());
    }
    // One that went out leaves the next picture and its own resends as they were.
    still.repeat_steady_games(at, true);
    still.resent(still.due());
    still.repeat_steady_games(beat, false);
    assert_eq!(still.due(), never.due());
    at += period * 2;
    still.new_picture(at);
    never.new_picture(at);
    assert_eq!(still.due(), never.due());
    still.repeat_steady_games(at, true);
    assert!(off(still.due(), at + period) < Duration::from_micros(1));
}

#[test]
fn only_a_client_with_a_queue_gets_them() {
    let vrr = Negotiated {
        vrr_low_latency: true,
        ..stream(60)
    };
    let pyrowave = Negotiated {
        codec: 3,
        ..stream(60)
    };
    let plain = stream(60);
    use SlowerGames::{Even, Repeat, Unsaid};
    for (said, stream, browser, repeats) in [
        // Moonlight, and Nightjar before 8.1.
        (Unsaid, &plain, false, true),
        (Unsaid, &vrr, false, false),
        (Unsaid, &plain, true, false),
        (Even, &plain, false, false),
        (Repeat, &plain, false, true),
        // Nightjar found that the display doesn't follow the pictures after all.
        (Repeat, &vrr, false, true),
        (Repeat, &pyrowave, false, false),
        (Unsaid, &pyrowave, false, false),
    ] {
        assert_eq!(
            StillRefresh::repeats(said, stream, browser),
            repeats,
            "{said:?}, browser {browser}, {stream:?}"
        );
    }
}
