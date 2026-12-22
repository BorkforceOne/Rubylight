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
            let period = 1000. / f64::from(fps);
            let ready = game(10., 1.5, |_| 1000. / rate);
            let [with, without] = both(fps, pacing, &ready, 10_000.);
            assert_new_ones_go_first(&name, &with, &without);
            // From 31 pictures on.
            let from = 32. * 1000. / rate;
            let late: Encodes = with.into_iter().filter(|(at, _)| *at > from).collect();
            let share = late.len() as f64 * period / (10_000. - from);
            assert!((0.98..1.01).contains(&share), "{name}: {share}");
            // One repeat is left out every 150 periods or so, and no two in a row.
            let every = (60. / rate * f64::from(fps) / 60.).round();
            let ahead = every - 1000. / rate / period * (1. - 1. / 150.);
            let expected_apart = every / ahead;
            let mut left_out = vec![];
            for pair in late.windows(2) {
                let gap = pair[1].0 - pair[0].0;
                if gap > 1.5 * period {
                    left_out.push(pair[0].0);
                }
                let beats = (gap / period).round().clamp(1., 2.);
                assert!((gap - beats * period).abs() < 3.2, "{name}: {gap} ms");
            }
            let expected = (10_000. - from) / period / expected_apart;
            assert!(
                (left_out.len() as f64 - expected).abs() < 1.5 + 0.2 * expected,
                "{name}: {left_out:?}"
            );
            for pair in left_out.windows(2) {
                let apart = (pair[1] - pair[0]) / period;
                let share = apart / expected_apart;
                assert!((0.65..1.2).contains(&share), "{name}: {apart} periods");
            }
        }
    }
}

#[test]
fn an_emulator_that_holds_its_rate_gets_them_too() {
    // 30 fps on an exact beat, but each picture up to this many ms early or
    // late, or 25, 42 and 33 ms apart in turn.
    let beat = |off: &dyn Fn(usize) -> f64| -> Vec<f64> {
        (0..900)
            .map(|n| 20. + n as f64 * 100. / 3. + off(n))
            .collect()
    };
    let early_or_late = |most: f64| beat(&|n| most * (2. * noise(n, 11) - 1.));
    for (name, ready, least) in [
        ("5 ms", early_or_late(5.), 0.85),
        ("8 ms", early_or_late(8.), 0.7),
        ("25, 42, 33 ms", beat(&|n| [0., -8.3, 0.][n % 3]), 0.9),
        ("a refresh of 120 Hz", beat(&|n| [0., -8.3][n % 2]), 0.9),
    ] {
        let [with, without] = both(60, Pacing::Arrival, &ready, 30_000.);
        assert_new_ones_go_first(name, &with, &without);
        let every = repeats(&with, 1100.) as f64 / new_ones(&with).len() as f64;
        assert!(every > least, "{name}: {every} a picture");
    }
}

#[test]
fn a_steady_game_on_a_144_hz_display_never_loses_them() {
    // Its pictures show at the fourth or the fifth refresh. A single one that
    // was early or late must not tilt the beat they are measured against.
    let mut ready = game(60., 2., |_| 1000. / 30.);
    for at in &mut ready {
        *at = (*at * 0.144).ceil() / 0.144;
    }
    let [with, without] = both(60, Pacing::Arrival, &ready, 60_000.);
    assert_new_ones_go_first("144 Hz", &with, &without);
    let late: Encodes = with.into_iter().filter(|(at, _)| *at > 1200.).collect();
    let alone = |pair: &&[(f64, Option<usize>)]| pair[0].1.is_some() && pair[1].1.is_some();
    // One in 75 is left out for slow displays: 24 of these 1764, a few more for
    // pictures that come early in a row.
    let left_out = late.windows(2).filter(alone).count();
    assert!((20..40).contains(&left_out), "{left_out}");
}

#[test]
fn an_uneven_game_goes_out_as_it_comes() {
    // Each picture 25 to 41.7 ms after the one before, at 30 fps on average, or
    // half as long in a stream at twice the rate; after a steady start.
    for (fps, scale) in [(60, 1.), (120, 0.5)] {
        for (seed, refresh) in [(3, None), (4, None), (5, Some(120.)), (6, Some(144.))] {
            let mut ready = game(5., 0.5, |_| 33.33 * scale);
            let mut at = 5000.;
            while at < 60_000. {
                ready.push(at);
                at += (25. + 16.7 * noise(ready.len(), seed)) * scale;
            }
            if let Some(refresh) = refresh.map(|refresh| refresh / scale) {
                for at in &mut ready {
                    *at = (*at * refresh / 1000.).ceil() * 1000. / refresh;
                }
            }
            let name = format!("{fps} fps, display {refresh:?}, {seed}");
            let [with, without] = both(fps, Pacing::Arrival, &ready, 60_000.);
            assert_new_ones_go_first(&name, &with, &without);
            let more = |from: f64, to: f64| {
                let within = |encodes: &Encodes| repeats(encodes, from) - repeats(encodes, to);
                (within(&with) - within(&without)) as f64 * scale / (to - from) * 33.33
            };
            assert!(more(2000., 5000.) > 0.9, "{name}: {}", more(2000., 5000.));
            // It lets go within a second, and seldom takes it up again by chance.
            assert!(
                more(6000., 60_000.) < 0.2,
                "{name}: {}",
                more(6000., 60_000.)
            );
        }
    }
}

/// 20 s of a game at `rate` on a 60 Hz display, which shows each picture at the
/// next refresh; every `late`-th is ready too late for it and waits for another.
fn on_60_hz(rate: f64, late: usize) -> Vec<f64> {
    let slip = |n: usize| if n % late == late - 1 { 16. } else { 0. };
    let ready = (0..(20. * rate) as usize).map(|n| n as f64 * 1000. / rate + 2. + slip(n));
    let mut shown: Vec<f64> = ready.map(|at| (at * 0.06).ceil()).collect();
    // Of two pictures for one refresh it shows the later one.
    shown.dedup();
    shown
        .into_iter()
        .map(|refresh| refresh / 0.06)
        .enumerate()
        .map(|(n, at)| at + 0.3 * noise(n, 5))
        .collect()
}

#[test]
fn a_game_that_slips_by_a_refresh_now_and_then_keeps_them() {
    // 33, 50, 17, 33 ms: the picture after a late one is on time again. Once
    // in five seconds and once a second; at 60 fps in a 120 fps stream the late
    // picture takes the refresh of the next one.
    for (fps, rate, late) in [(60, 30., 150), (60, 30., 30), (60, 20., 60), (120, 60., 60)] {
        let name = format!("{rate} on {fps}, every {late}th late");
        let ready = on_60_hz(rate, late);
        let [with, without] = both(fps, Pacing::Arrival, &ready, 20_000.);
        assert_new_ones_go_first(&name, &with, &without);
        // One in 75 is left out for slow displays, and a slip leaves two out.
        let beats = f64::from(fps) / rate - 1.;
        let every = repeats(&with, 2000.) as f64 / (18. * rate * beats);
        assert!((0.8..1.05).contains(&every), "{name}: {every} of them");
    }
    // Five times a second and more is no beat any more, and neither is what a
    // 60 Hz screen makes of a rate close to half its own.
    for (rate, late) in [(30., 6), (30., 4)]
        .into_iter()
        .chain([25., 28., 32., 35.].map(|rate| (rate, usize::MAX)))
    {
        let ready = on_60_hz(rate, late);
        let [with, without] = both(60, Pacing::Arrival, &ready, 20_000.);
        assert_eq!(with, without, "{rate}, every {late}th late");
    }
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
fn a_game_a_little_off_half_the_rate_does_not_fill_the_queue() {
    // With a repeat for each picture 30.5 fps makes 61 a second, which a 60 Hz
    // display showed later and later: by a second after a minute.
    for (fps, half) in [(60, 30.), (120, 60.)] {
        for off in [0.99, 1.01, 1.017] {
            for slower in [1., 59.92 / 60.] {
                let (rate, refresh) = (half * off, f64::from(fps) * slower);
                let ready = game(120., 0.5, |_| 1000. / rate);
                let [with, without] = both(fps, Pacing::Arrival, &ready, 120_000.);
                let name = format!("{rate} on {fps} at {refresh} Hz");
                assert_new_ones_go_first(&name, &with, &without);
                let every = repeats(&with, 1000.) as f64 / new_ones(&with).len() as f64;
                assert!(every > 0.9, "{name}: {every} a picture");
                let wait = queued(&with, refresh) * f64::from(fps) / 1000.;
                assert!(wait < 0.6, "{name}: {wait} periods");
            }
        }
    }
}

#[test]
fn a_game_off_the_streams_beat_gets_none() {
    for (fps, rate) in [
        (60, 24.),
        (60, 25.),
        (60, 27.),
        (60, 28.),
        (60, 32.),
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
    assert_eq!(within(&with, 0., 2900.), within(&without, 0., 2900.));
    // Known after 30 distances but for the two strays, and over within a few new
    // ones, in which no new picture waits for a repeat either.
    assert!((28..=31).contains(&within(&with, 3000., 4000.)));
    assert_eq!(within(&with, 4150., 6000.), within(&without, 4150., 6000.));
    assert!(within(&with, 4000., 4150.) <= 6);
    assert!((28..=31).contains(&within(&with, 7000., 8000.)));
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
fn a_real_change_of_rate_ends_them_at_once() {
    // At the full rate the first picture already leaves no room for a repeat.
    // Half of it needs repeats too, and is steady again after 30 distances.
    for (fps, slow, fast) in [(60, 30., 60.), (120, 60., 120.), (120, 30., 60.)] {
        let gap = 1000. / fast;
        let mut ready = game(3., 0.5, |_| 1000. / slow);
        ready.extend(game(3., 0.5, |_| gap).iter().map(|at| 3000. + at));
        let [with, without] = both(fps, Pacing::Arrival, &ready, 6000.);
        let name = format!("{slow} to {fast} on {fps}");
        assert_new_ones_go_first(&name, &with, &without);
        let gone = if fast == f64::from(fps) { 1.5 } else { 3.5 };
        let (from, to) = (3000. + gone * gap, 3000. + 9.5 * gap);
        let between = |encodes: &Encodes| repeats(encodes, from) - repeats(encodes, to);
        assert_eq!(between(&with), between(&without), "{name}");
        assert!(repeats(&with, 2000.) > repeats(&with, 3000.) + 20, "{name}");
    }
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
    for _ in 0..31 {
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
    // Two more missing so soon after the first isn't steady any more: only what
    // any picture gets.
    for apart in [4, 2, 4, 2] {
        at += period * apart;
        still.new_picture(at);
    }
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
    for _ in 0..31 {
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
    for _ in 0..31 {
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
