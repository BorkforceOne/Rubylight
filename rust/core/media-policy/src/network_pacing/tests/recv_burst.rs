//! Replays pictures through the pacer with every one held to the small-buffer cap, and with
//! [`RecvBurst`] letting those that fit leave at the route's pace.
use super::*;

const PACKET: usize = 1408;
const WIRE: u64 = (PACKET + 66) as u64;
const ROUTE: u64 = 800_000_000;

#[derive(Clone, Copy)]
struct Picture {
    ready: Duration,
    packets: usize,
    recovery: bool,
}

struct Replay {
    /// First and last batch of each picture, from its `ready`.
    spans: Vec<(Duration, Duration)>,
    batches: Vec<(Duration, u64)>,
    bursts: usize,
}

impl Replay {
    fn run(pictures: &[Picture], kib: u32, cap: u64, bursts: bool) -> Self {
        let start = Instant::now();
        let mut pacer = Pacer::new(start);
        let mut burst = RecvBurst::new(kib, start);
        let mut now = start;
        let mut replay = Self {
            spans: Vec::new(),
            batches: Vec::new(),
            bursts: 0,
        };
        for picture in pictures {
            let ready = start + picture.ready;
            now = now.max(ready);
            let admitted = bursts
                && !picture.recovery
                && burst.admit(now, &pacer, picture.packets as u64 * WIRE);
            let bps = if admitted { ROUTE } else { cap };
            if bursts && !admitted {
                burst.hold(&mut pacer);
            }
            replay.bursts += usize::from(admitted);
            let limit = batch_payload_limit(bps, PACKET, false, recv_buf_batch_cap(kib, 64 * 1024));
            let mut left = picture.packets;
            let mut first = None;
            while left > 0 {
                let count = left.min(limit / PACKET);
                now = now.max(pacer.due()) + Duration::from_micros(20);
                pacer.sent(now, count * PACKET, count, false, bps);
                burst.sent(now, count * PACKET, count, false, admitted.then_some(cap));
                replay.batches.push((now - start, count as u64 * WIRE));
                first.get_or_insert(now - ready);
                left -= count;
            }
            replay.spans.push((first.unwrap(), now - ready));
        }
        replay
    }

    /// The most wire bytes any [`RECV_BUF_DRAIN_WINDOW`] carried.
    fn worst_window(&self) -> u64 {
        (0..self.batches.len())
            .map(|first| {
                let until = self.batches[first].0 + RECV_BUF_DRAIN_WINDOW;
                self.batches[first..]
                    .iter()
                    .take_while(|&&(at, _)| at < until)
                    .map(|&(_, bytes)| bytes)
                    .sum()
            })
            .max()
            .unwrap()
    }
}

/// Pictures of one size at `fps`.
fn steady(count: u32, fps: u32, packets: usize) -> Vec<Picture> {
    (0..count)
        .map(|n| Picture {
            ready: Duration::from_secs(1) * n / fps,
            packets,
            recovery: false,
        })
        .collect()
}

fn demand(packets: usize, fps: u32) -> u64 {
    packets as u64 * WIRE * 8 * u64::from(fps)
}

fn cap(kib: u32, kbps: u32, packets: usize, fps: u32) -> u64 {
    apply_recv_buf_pace_cap(ROUTE, 0, kib, kbps, demand(packets, fps))
}

#[test]
fn an_ordinary_picture_that_fits_a_small_buffer_leaves_at_the_route_pace() {
    // Bitrate, rate, 1392-byte packets with 10 % parity. Then the milliseconds from the first
    // batch to the last, all capped and with bursts. The last batch's own wire time is not in
    // it, and after an idle gap the first interval is SEND_SLACK shorter.
    for (kib, kbps, fps, packets, capped_ms, burst_ms) in [
        (208, 20_000, 60, 35, 3.8..5.2, 0.0..0.7),
        (208, 30_000, 60, 50, 5.5..7.3, 0.0..1.0),
        (208, 40_000, 120, 34, 3.8..5.2, 0.0..0.7),
        // Two of these pictures nearly fill 16 ms: all of them stay capped.
        (208, 50_000, 120, 42, 4.5..6.3, 4.5..6.3),
        (256, 38_000, 60, 64, 6.0..7.8, 0.0..1.2),
        // 124 KB is past half of 208 KiB: this stream stays as it was.
        (208, 50_000, 60, 84, 10.5..12.5, 10.5..12.5),
        // So does one whose pictures need most of the period.
        (208, 100_000, 60, 168, 13.0..15.0, 13.0..15.0),
    ] {
        let pictures = steady(120, fps, packets);
        let cap = cap(kib, kbps, packets, fps);
        let suits = recv_burst_suits(kib, demand(packets, fps), Duration::from_secs(1) / fps);
        assert_eq!(suits, burst_ms.end < 2., "{kib} KiB {kbps} kbps {fps} fps");
        for (bursts, expected) in [(false, capped_ms), (true, burst_ms)] {
            let replay = Replay::run(&pictures, kib, cap, bursts && suits);
            for (n, (first, last)) in replay.spans.iter().enumerate() {
                let ms = (*last - *first).as_secs_f64() * 1000.;
                assert!(
                    expected.contains(&ms),
                    "{kib} KiB {kbps} kbps {fps} fps bursts {bursts}: picture {n} took {ms} ms"
                );
            }
        }
    }
}

#[test]
fn a_burst_leaves_room_for_page_sized_packet_memory() {
    // 4 KiB data page plus a 256-byte sk_buff, charged against twice the grant.
    for kib in [128u32, 208, 256, 512, 1023] {
        let limit = recv_burst_limit_bytes(kib).unwrap();
        assert_eq!(limit, u64::from(kib) * 512);
        let charged = (limit / WIRE) * (4096 + 256);
        let socket = u64::from(kib) * 1024 * 2;
        assert!(
            charged * 100 <= socket * 75,
            "{kib} KiB: {charged} of {socket}"
        );
    }
}

#[test]
fn bursts_never_delay_a_picture_nor_exceed_the_capped_window() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    let mut admitted = 0;
    for round in 0..400 {
        let kib = [128, 208, 256, 512, 1023][random(5) as usize];
        let fps = [30, 60, 90, 120, 240][random(5) as usize];
        let average = 8 + random(u64::from(kib) * 1024 / WIRE) as usize;
        let pictures: Vec<_> = steady(80, fps, average)
            .into_iter()
            .map(|picture| {
                let recovery = random(12) == 0;
                Picture {
                    ready: picture.ready + Duration::from_micros(random(3_000)),
                    packets: average / 2
                        + 1
                        + random(average as u64) as usize * if recovery { 2 } else { 1 },
                    recovery,
                }
            })
            .collect();
        let cap = cap(kib, 10_000, average, fps);
        let before = Replay::run(&pictures, kib, cap, false);
        let after = Replay::run(&pictures, kib, cap, true);
        admitted += after.bursts;
        let us = Duration::from_micros(1);
        for (n, picture) in pictures.iter().enumerate() {
            assert!(
                after.spans[n].1 <= before.spans[n].1 + us,
                "round {round} picture {n} finished later"
            );
            if picture.recovery {
                let (a, b) = (after.spans[n], before.spans[n]);
                assert!(
                    a.0.abs_diff(b.0) <= us && a.1.abs_diff(b.1) <= us,
                    "round {round} recovery picture {n} moved: {b:?} to {a:?}"
                );
            }
        }
        let allowed = before
            .worst_window()
            .max(recv_buf_burst_bytes(kib).unwrap());
        assert!(
            after.worst_window() <= allowed,
            "round {round}: {} past {allowed}",
            after.worst_window()
        );
    }
    assert!(admitted > 5_000, "only {admitted} bursts");
}

/// The mean change of the last batch's delay from one picture to the next, in milliseconds.
fn unevenness(replay: &Replay) -> f64 {
    let steps = replay.spans.windows(2);
    let count = steps.len() as f64;
    steps
        .map(|pair| pair[0].1.abs_diff(pair[1].1).as_secs_f64() * 1000.)
        .sum::<f64>()
        / count
}

#[test]
fn a_stream_that_gets_bursts_arrives_more_evenly() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % 1_000) as f64 / 1_000.
    };
    let (mut suited, mut refused) = (0, 0);
    for kib in [208u32, 256, 512] {
        for fps in [60u32, 75, 90, 100, 120, 144, 165, 240] {
            for share in 5..60 {
                let average = u64::from(kib) * 1024 * share / 100 / WIRE;
                let needed = demand(average as usize, fps);
                if !recv_burst_suits(kib, needed, Duration::from_secs(1) / fps) {
                    refused += 1;
                    continue;
                }
                suited += 1;
                let mut pictures = steady(600, fps, 0);
                for picture in &mut pictures {
                    // 0.6 to 1.4 of the average, most of them near it.
                    let scale = 0.6 + 0.4 * (random() + random());
                    picture.packets = (average as f64 * scale).ceil() as usize;
                }
                let cap = cap(kib, 10_000, average as usize, fps);
                let before = Replay::run(&pictures, kib, cap, false);
                let after = Replay::run(&pictures, kib, cap, true);
                assert!(
                    after.bursts * 100 >= pictures.len() * 80,
                    "{kib} KiB {fps} fps {share} %: {} bursts",
                    after.bursts
                );
                assert!(
                    unevenness(&after) <= unevenness(&before),
                    "{kib} KiB {fps} fps {share} %: {} after {}",
                    unevenness(&after),
                    unevenness(&before)
                );
            }
        }
    }
    assert!(suited > 100 && refused > 100, "{suited} and {refused}");
}

#[test]
fn large_and_unknown_buffers_are_never_touched() {
    let start = Instant::now();
    for kib in [0, SMALL_RECV_BUF_THRESHOLD_KIB, 5632] {
        assert_eq!(recv_burst_limit_bytes(kib), None);
        assert!(!recv_burst_suits(kib, 1, Duration::from_millis(16)));
        let mut burst = RecvBurst::new(kib, start);
        let mut pacer = Pacer::new(start);
        for n in 1..50u32 {
            let now = start + Duration::from_millis(1) * n;
            assert!(!burst.admit(now, &pacer, WIRE));
            burst.sent(now, PACKET, 1, false, None);
            pacer.sent(now, PACKET, 1, false, ROUTE);
            let due = pacer.due();
            burst.hold(&mut pacer);
            assert_eq!(pacer.due(), due);
        }
    }
}

/// 1440p60 HEVC at a fixed 200 Mbps with a 256 KiB receiver (#291).
/// Run both schedules with identical batch sizes and a deterministic clock.
#[test]
fn a_paced_prefix_can_leave_room_for_a_fast_finish_without_borrowing_from_the_next_picture() {
    const FIXED: u64 = 200_000_000;
    const CAP: u64 = 98_304_000;
    let start = Instant::now();
    let replay = |packets: usize, earlier: usize, allow_tail: bool| {
        let mut pacer = Pacer::new(start);
        let mut receiver = RecvBurst::new(256, start);
        if earlier > 0 {
            receiver.sent(start, earlier * PACKET, earlier, false, None);
        }
        let ready = start + Duration::from_millis(8);
        let mut tail = receiver
            .fixed_tail(packets as u64 * WIRE, FIXED)
            .filter(|_| allow_tail);
        let mut rate = CAP;
        let mut last = ready;
        let mut fast_bytes = 0;
        let batch = batch_payload_limit(CAP, PACKET, false, 32 * 1024) / PACKET;
        let mut left = packets;
        while left > 0 {
            let count = left.min(batch);
            last = ready.max(pacer.due());
            let burst = rate == FIXED;
            if burst {
                fast_bytes += count as u64 * WIRE;
            }
            pacer.sent(last, count * PACKET, count, false, rate);
            receiver.sent(last, count * PACKET, count, false, burst.then_some(CAP));
            if let Some(bps) = receiver.admit_tail(&mut tail, &pacer, count * WIRE as usize) {
                rate = bps;
            }
            left -= count;
        }
        receiver.hold(&mut pacer);
        (last - ready, pacer.due() - ready, fast_bytes)
    };
    for packets in 89..=133 {
        let (before, due, _) = replay(packets, 0, false);
        let (after, held, fast) = replay(packets, 0, true);
        assert!(after + Duration::from_millis(4) < before);
        assert!(held.abs_diff(due) <= Duration::from_micros(1));
        assert!(fast <= 128 * 1024);
    }
    // A previous picture still occupies the window, or this one needs more
    // than a full window even in isolation. Keep the cap throughout.
    for (packets, earlier) in [(110, 30), (134, 0), (235, 0)] {
        assert_eq!(
            replay(packets, earlier, true),
            replay(packets, earlier, false)
        );
    }
}
