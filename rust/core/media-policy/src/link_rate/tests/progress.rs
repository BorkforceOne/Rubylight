//! Progress needs regular pings and a growing video lag, even if the round trip stays flat.

use super::*;
use rubylight_protocol::control::{ping_frame, progress_ping};

#[test]
fn legacy_unknown_and_unmarked_progress_pings_are_freshness_only() {
    assert_eq!(ping_frame(&progress_ping(0)), None);
    assert_eq!(ping_frame(&[4, 0, 0, 0, 0, 0, b'R', 1]), None);
    assert_eq!(ping_frame(&[4, 0, 1, 0, 0, 0, 0, 0]), None);
    assert_eq!(ping_frame(&[4, 0, 1, 0, 0, 0, b'R', 2]), None);
    assert_eq!(ping_frame(&[4, 0, 1]), None);
    assert_eq!(ping_frame(&progress_ping(u32::MAX)), Some(u32::MAX));
}

fn first_cut(
    wireless: bool,
    pyrowave: bool,
    busy: bool,
    rtt: u64,
    mut received: impl FnMut(u32) -> u32,
) -> Option<(u32, Change)> {
    let stream = Negotiated {
        codec: if pyrowave { 3 } else { 2 },
        client_wireless: wireless,
        fps: 120,
        ..stream(50_188)
    };
    let mut rate = LinkRate::new(true, &stream, 0, 20);
    let start = Instant::now();
    for at in (0..=3000u32).step_by(100) {
        let now = start + Duration::from_millis(u64::from(at));
        let frame = at * 120 / 1000;
        for offset in 0..12 {
            let time = now - Duration::from_micros(u64::from(offset) * 8333);
            rate.on_sent(frame.wrapping_sub(offset), 48, 69_000, time);
        }
        rate.on_ping(now, &progress_ping(received(at)));
        let rtt = Duration::from_millis(if at < 1000 { 7 } else { rtt });
        rate.tick(now, rtt, 20, Duration::from_micros(8333), 50_188, busy);
        if let Some(change) = rate.take_change() {
            return Some((at, change));
        }
    }
    None
}

#[test]
fn falling_wifi_progress_cuts_before_the_first_loss_even_when_rtt_lags() {
    let slow = |at: u32| at.min(1000) * 120 / 1000 + at.saturating_sub(1000) * 36 / 1000;
    let (at, change) = first_cut(true, false, true, 39, slow).unwrap();
    assert!(at <= 1400);
    assert_eq!(change.reason, "queue");
    assert_eq!(change.delivered_kbps, 18_400);
    assert!((22_000..=27_000).contains(&change.to_kbps));
    let (flat_at, flat) = first_cut(true, false, true, 7, slow).unwrap();
    assert_eq!((flat_at, flat.to_kbps), (at, change.to_kbps));
    assert!(first_cut(true, false, false, 39, slow).is_none());
    assert!(first_cut(false, false, true, 39, slow).is_none());
    assert!(first_cut(true, true, true, 39, slow).is_none());
    assert!(first_cut(true, false, true, 39, |_| 0).is_none());
    assert!(first_cut(true, false, true, 39, |_| u32::MAX / 2).is_none());
}

#[test]
fn healthy_progress_a_pause_or_a_flat_delay_step_keeps_the_requested_rate() {
    for pause in [0, 100, 150, 200] {
        assert!(
            first_cut(true, false, true, 39, |at| {
                let seen = if (1000..=1000 + pause).contains(&at) {
                    1000
                } else {
                    at
                };
                seen * 120 / 1000
            })
            .is_none()
        );
    }
    assert!(
        first_cut(true, false, true, 39, |at| {
            if at == 1400 { 120 } else { at * 120 / 1000 }
        })
        .is_none()
    );
}

/// A fresh ping may still name the same picture during a pause, even on a busy stream.
#[test]
fn video_pauses_and_host_gaps_are_not_a_slow_wireless_link() {
    for (host, duration) in [
        (false, 200),
        (false, 250),
        (false, 300),
        (false, 400),
        (true, 250),
        (true, 300),
        (true, 500),
    ] {
        let mut cuts = 0;
        for phase in (0..100u32).step_by(5) {
            let stream = Negotiated {
                client_wireless: true,
                fps: 120,
                ..stream(50_188)
            };
            let mut rate = LinkRate::new(true, &stream, 0, 20);
            let start = Instant::now();
            let mut last = 0;
            let pause = 1000 + phase..1000 + phase + duration;
            for at in (0..=2000u32).step_by(4) {
                let now = start + Duration::from_millis(u64::from(at));
                if at % 8 == 0 && !(host && pause.contains(&at)) {
                    let frame = at / 8 + 1;
                    rate.on_sent(frame, 48, 69_000, now);
                    if !pause.contains(&at) {
                        last = frame;
                    }
                }
                if at % 100 == 0 {
                    rate.on_ping(now, &progress_ping(last));
                }
                let rtt = Duration::from_millis(if at < 900 { 7 } else { 10 });
                rate.tick(now, rtt, 20, Duration::from_micros(8333), 50_188, true);
                if rate.take_change().is_some() {
                    cuts += 1;
                    break;
                }
            }
        }
        eprintln!("pause host={host} duration={duration} cuts={cuts}/20");
        assert_eq!(cuts, 0, "host={host} duration={duration}");
    }
}

#[test]
fn one_late_interval_after_a_brief_slowdown_does_not_cut() {
    // Lag grows through 8, 33 and 83 ms, then reaches 150 ms for one ping.
    let brief = |at: u32| {
        let late_frames = match at {
            1000 => 1,
            1100 => 4,
            1200 => 10,
            1300 => 18,
            _ => 0,
        };
        at * 120 / 1000 - late_frames
    };
    assert!(first_cut(true, false, true, 39, brief).is_none());
}

#[test]
fn healthy_video_keeps_its_rate_even_if_the_return_path_slows_down() {
    for fps in [120, 240] {
        for extra in [0, 40] {
            let stream = Negotiated {
                client_wireless: true,
                fps,
                ..stream(50_188)
            };
            let mut rate = LinkRate::new(true, &stream, 0, 20);
            let start = Instant::now();
            let period = Duration::from_secs(1) / fps;
            let mut sent = 0;
            let mut ping = 100u32;
            for at in (0..=2400u32).step_by(4) {
                let now = start + Duration::from_millis(u64::from(at));
                let frame = at * fps / 1000 + 1;
                if frame > sent {
                    rate.on_sent(frame, 48, 69_000, now);
                    sent = frame;
                }
                // Each of four pings takes longer to return. The video itself stays current.
                let delay = (ping.saturating_sub(1000) / 100).min(4) * extra;
                if ping + delay == at {
                    rate.on_ping(now, &progress_ping(ping * fps / 1000 + 1));
                    ping += 100;
                }
                let rtt = Duration::from_millis(if at < 1000 { 7 } else { 39 });
                rate.tick(now, rtt, 20, period, 50_188, true);
                assert!(
                    rate.take_change().is_none(),
                    "{fps} fps, {extra} ms, at {at}"
                );
            }
        }
    }
}
