//! The burst schedule, and a model of what a hitch costs a desktop client with it and without.
use super::*;
use crate::audio_cadence::{Captured, Sent, Trace};

const MS5: Duration = Duration::from_millis(5);
const MS10: Duration = Duration::from_millis(10);

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// Each packet's wait from the start of its pass, in ms.
fn waits(
    schedule: &mut BurstSchedule,
    now: Instant,
    interval: Duration,
    packets: usize,
) -> Vec<u64> {
    let pass = schedule.pass(now, interval, packets);
    (0..packets)
        .map(|index| {
            pass.send_at(index)
                .map_or(0, |at| at.saturating_duration_since(now).as_millis() as u64)
        })
        .collect()
}

/// The rule before the schedule: a burst starts over at its own pass.
fn from_the_pass_start(interval: Duration, index: usize, packets: usize) -> Duration {
    if packets < 3 || interval * (packets - 1) as u32 > SPAN {
        return Duration::ZERO;
    }
    interval * index as u32
}

#[test]
fn a_stall_burst_is_paced_at_the_packet_interval_only_for_short_bursts() {
    let start = Instant::now();
    let alone = |interval, index, packets| {
        BurstSchedule::default()
            .pass(start, interval, packets)
            .send_at(index)
    };
    // With no pass before it, a burst is spaced from its own start.
    assert_eq!(alone(MS10, 0, 3), Some(start));
    assert_eq!(alone(MS10, 2, 3), Some(start + ms(20)));
    // An ordinary one- or two-packet pass is never delayed.
    assert_eq!(alone(MS10, 1, 2), None);
    // A burst spanning more than 25 ms is sent as it comes.
    assert_eq!(alone(MS10, 3, 4), None);
    assert_eq!(alone(ms(8), 3, 4), Some(start + ms(24)));
    assert_eq!(alone(ms(32), 2, 3), None);
    // An empty pass has nothing to send and leaves the schedule alone.
    let mut schedule = BurstSchedule::default();
    schedule.pass(start, MS5, 2);
    assert_eq!(schedule.pass(start + ms(9), MS5, 0).send_at(0), None);
    assert_eq!(waits(&mut schedule, start + ms(20), MS5, 4), [0; 4]);
}

#[test]
fn late_packets_leave_at_once_and_early_ones_keep_their_slot() {
    let start = Instant::now();
    let after = |at, packets, interval| {
        let mut schedule = BurstSchedule::default();
        waits(&mut schedule, start, interval, 2);
        waits(&mut schedule, start + ms(at), interval, packets)
    };
    // Two 10 ms periods read together, the first 10 ms late: all four belong at or before now.
    assert_eq!(after(20, 4, MS5), [0, 0, 0, 0]);
    // The same four handed over early: only what is due leaves.
    assert_eq!(after(12, 4, MS5), [0, 0, 3, 8]);
    assert_eq!(after(0, 4, MS5), [0, 5, 10, 15]);
    // Three periods: 20 ms of sound at once, the rest an interval each.
    assert_eq!(after(30, 6, MS5), [0, 0, 0, 0, 5, 10]);
    // 10 ms packets: two at once.
    assert_eq!(after(30, 3, MS10), [0, 0, 10]);
}

#[test]
fn a_steady_endpoint_with_whole_packets_in_its_period_keeps_its_spacing() {
    let start = Instant::now();
    // One or two packets a pass, and drivers that deliver 15, 20 or 30 ms at a time.
    for (interval, packets) in [(MS5, 1), (MS5, 2), (MS10, 1), (MS5, 3), (MS5, 4), (MS5, 6)] {
        // The device clock runs 100 ppm slow, on time or fast, for ten minutes.
        for drift in [-100i64, 0, 100] {
            let mut schedule = BurstSchedule::default();
            let period = interval.as_nanos() as i64 * packets as i64;
            let period = Duration::from_nanos((period + period * drift / 1_000_000) as u64);
            for pass in 0..600_000 / (5 * packets as u32) {
                let now = start + period * pass;
                let slots = schedule.pass(now, interval, packets);
                for index in 0..packets {
                    let wait = slots
                        .send_at(index)
                        .map_or(Duration::ZERO, |at| at.saturating_duration_since(now));
                    let before = from_the_pass_start(interval, index, packets);
                    assert!(
                        wait <= before && before - wait <= Duration::from_micros(4),
                        "{packets} packets, {drift} ppm, pass {pass}: {wait:?} for {before:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_steady_endpoint_with_an_uneven_period_never_sends_later_and_keeps_the_order() {
    let base = Instant::now();
    // 10.16, 10.67 (512 frames), 12.5 and 16 ms of sound a pass: passes of two and three, or
    // three and four 5 ms packets alternate, and the longer ones leave partly earlier than before.
    for period in [10_160_000u64, 10_666_667, 12_500_000, 16_000_000] {
        let mut schedule = BurstSchedule::default();
        let (mut read, mut busy, mut busy_before) = (0, base, base);
        for pass in 1..=20_000u64 {
            let due = base + Duration::from_nanos(period * pass);
            let packets = (period * pass / 5_000_000 - read) as usize;
            read += packets as u64;
            assert!(
                busy <= due && busy_before <= due,
                "a steady pass is on time"
            );
            let slots = schedule.pass(due, MS5, packets);
            for index in 0..packets {
                let at = slots.send_at(index).unwrap_or(due).max(due);
                let before = due + from_the_pass_start(MS5, index, packets);
                assert!(at <= before, "{period} ns, pass {pass}, packet {index}");
                assert!(at >= busy, "{period} ns, pass {pass}, packet {index}");
                (busy, busy_before) = (at, before);
            }
        }
    }
    // 10.67 ms: two packets at 74.67 ms, then three at 85.33 ms. They left after 0, 5 and 10 ms.
    let mut schedule = BurstSchedule::default();
    schedule.pass(base + Duration::from_nanos(7 * 10_666_667), MS5, 2);
    let now = base + Duration::from_nanos(8 * 10_666_667);
    let pass = schedule.pass(now, MS5, 3);
    let waits = [0, 1, 2].map(|index| {
        pass.send_at(index)
            .unwrap()
            .saturating_duration_since(now)
            .as_micros()
    });
    assert_eq!(waits, [0, 0, 4333]);
}

#[test]
fn a_long_stall_starts_a_new_schedule() {
    let start = Instant::now();
    // A stall, another device or a suspended PC: the backlog keeps its even spacing.
    for gap in [46, 60, 1_000, 3_600_000] {
        let mut schedule = BurstSchedule::default();
        waits(&mut schedule, start, MS5, 2);
        let now = start + ms(gap);
        assert_eq!(
            waits(&mut schedule, now, MS5, 4),
            [0, 5, 10, 15],
            "{gap} ms"
        );
        // And the next pass carries on from there.
        assert_eq!(waits(&mut schedule, now + ms(20), MS5, 4), [0, 5, 10, 15]);
    }
}

#[test]
fn no_packet_leaves_later_than_in_the_same_pass_before_and_20_ms_at_most_leave_together() {
    let start = Instant::now();
    for interval in [ms(1), ms(3), MS5, ms(8), MS10, ms(12), ms(32)] {
        for first in 0..8 {
            for gap in 0..90 {
                for packets in 1..12 {
                    let mut schedule = BurstSchedule::default();
                    schedule.pass(start, interval, first);
                    let now = start + ms(gap);
                    let pass = schedule.pass(now, interval, packets);
                    let sends: Vec<Instant> = (0..packets)
                        .map(|index| pass.send_at(index).unwrap_or(now).max(now))
                        .collect();
                    assert!(sends.is_sorted());
                    for (index, &at) in sends.iter().enumerate() {
                        assert!(at <= now + from_the_pass_start(interval, index, packets));
                    }
                    if packets >= 3 && interval * (packets - 1) as u32 <= SPAN {
                        let together = sends.iter().filter(|&&at| at == now).count();
                        assert!(together <= 2 || interval * together as u32 <= AT_ONCE);
                    }
                }
            }
        }
    }
}

/// The promise is for one pass. A pass that ends sooner can split the backlog of the next hitch
/// differently, and a packet of that one may then leave later than it did.
#[test]
fn two_hitches_in_a_row_keep_the_promise_for_each_pass_only() {
    const MS2: Duration = Duration::from_millis(2);
    let base = Instant::now();
    let before = |packets| -> Vec<u64> {
        (0..packets)
            .map(|index| from_the_pass_start(MS2, index, packets).as_millis() as u64)
            .collect()
    };
    // 5.1 PCM, 2 ms packets, 10 ms a delivery; the thread is held at 20-30 and 45-95 ms.
    let mut schedule = BurstSchedule::default();
    waits(&mut schedule, base + ms(10), MS2, 5);
    // The first hitch: the last of ten leaves at 38 ms instead of 48, so the pass at 40 ms is on
    // time. Before, the thread was still pacing then.
    assert_eq!(
        waits(&mut schedule, base + ms(30), MS2, 10),
        [0, 0, 0, 0, 0, 0, 2, 4, 6, 8]
    );
    assert_eq!(before(10).last(), Some(&18));
    assert_eq!(waits(&mut schedule, base + ms(40), MS2, 5), [0, 2, 4, 6, 8]);
    // The second: ten packets are left for the pass at 95 ms. It is too late for the old schedule
    // and spaced as the same pass was before, its last packet at 113 ms.
    let second = waits(&mut schedule, base + ms(95), MS2, 10);
    assert_eq!(second, before(10));
    assert_eq!(95 + second[9], 113);
    // Before, that pass read the 40 ms delivery too: 15 packets, too many to pace, all at 95 ms.
    assert_eq!(before(15), [0; 15]);
}

/// The desktop client's concealment (`playout.rs`), without sound: 5 ms packets into a device
/// that takes 10 ms at a time and starts with a 10 ms lead. Returns the packets it concealed.
fn concealed(sent_ms: &[f64], phase_ms: f64) -> usize {
    const PACKET: i32 = 5;
    let (mut queued, mut owed, mut run, mut concealed) = (0, 0, 0, 0);
    let mut primed = false;
    let mut arrivals = sent_ms.iter().peekable();
    let end = sent_ms[sent_ms.len() - 1];
    let mut pull = phase_ms;
    while pull < end {
        while arrivals.next_if(|&&at| at <= pull).is_some() {
            if owed > 0 {
                owed -= 1;
                continue;
            }
            if !primed {
                (primed, queued) = (true, 10);
            }
            queued += PACKET;
            run = 0;
        }
        if primed {
            let lacks = ((10 - queued).max(0) + PACKET - 1) / PACKET;
            let filled = lacks.min((40 - run) / PACKET);
            queued = (queued + filled * PACKET - 10).max(0);
            run += filled * PACKET;
            owed += filled;
            concealed += filled as usize;
        }
        pull += 10.;
    }
    concealed
}

/// 20 ms at a time out of a device's periods of 1024 samples, as ScreenCaptureKit delivers it: how
/// far apart the earliest and the latest packet are, against an even beat, and the most packets
/// that leave within a millisecond.
fn from_a_mac(mut schedule: BurstSchedule) -> (Duration, usize) {
    let start = Instant::now();
    let period = Duration::from_nanos(1024 * 1_000_000_000 / 48_000);
    let arrives = |delivery: u32| start + period * ((delivery + 1) * 960).div_ceil(1024);
    let (mut sent, mut read, mut free) = (Vec::new(), 0, start);
    while read < 200 {
        let now = arrives(read).max(free);
        let mut packets = 0;
        while arrives(read) <= now {
            (read, packets) = (read + 1, packets + 4);
        }
        let pass = schedule.pass(now, MS5, packets);
        for index in 0..packets {
            free = pass.send_at(index).unwrap_or(now).max(now);
            sent.push(free);
        }
    }
    // Without the first second, where the schedule settles.
    let late = |(number, at): (usize, &Instant)| *at + ms(1000) - MS5 * number as u32;
    let late: Vec<_> = sent.iter().enumerate().skip(200).map(late).collect();
    let together = |at: &Instant| {
        let near = |other: &&Instant| **other >= *at && **other - *at < ms(1);
        sent.iter().filter(near).count()
    };
    (
        *late.iter().max().unwrap() - *late.iter().min().unwrap(),
        sent[200..].iter().map(together).max().unwrap(),
    )
}

#[test]
fn two_mac_deliveries_together_keep_the_packets_apart() {
    let (spread, together) = from_a_mac(BurstSchedule::default());
    assert!(spread > ms(30) && together == 8, "{spread:?} {together}");
    let (spread, together) = from_a_mac(BurstSchedule::for_double_deliveries(ms(20)));
    assert!(spread < ms(21) && together <= 2, "{spread:?} {together}");
}

/// A stream whose endpoint delivers 10 ms at a time, with the deliveries `held` (by number) read
/// together with the next one, through the cadence trace the host can record.
fn stream(held: std::ops::Range<u64>, scheduled: bool) -> Trace {
    let base = Instant::now();
    let since = |at: Instant| at.duration_since(base).as_secs_f64() * 1000.;
    let mut trace = Trace::new();
    let mut schedule = BurstSchedule::default();
    let mut waiting = 0;
    let mut busy = base;
    for period in 0..200u64 {
        waiting += 2;
        if held.contains(&period) {
            continue;
        }
        // The pass before may still be pacing its burst.
        let now = (base + MS10 * period as u32).max(busy);
        let pass = schedule.pass(now, MS5, waiting);
        for index in 0..waiting {
            let number = (period + 1) * 2 - (waiting - index) as u64;
            let at = if scheduled {
                pass.send_at(index).unwrap_or(now).max(now)
            } else {
                now + from_the_pass_start(MS5, index, waiting)
            };
            trace.capture(Captured {
                read_ms: since(now),
                device_qpc_ms: (number / 2 * 10) as f64,
                position: number * 240,
                frames: 240,
                flags: 0,
            });
            trace.send(Sent {
                send_ms: since(at),
                position: number * 240,
            });
            busy = at;
        }
        waiting = 0;
    }
    trace
}

/// Mean and most packets concealed over the device's phases, and how long after its delivery was
/// due the hitch's last packet left.
fn cost(held: std::ops::Range<u64>, scheduled: bool) -> (f64, usize, f64) {
    let trace = stream(held.clone(), scheduled);
    let sent: Vec<f64> = trace.sent.iter().map(|sent| sent.send_ms).collect();
    let phases: Vec<usize> = (0..20)
        .map(|phase| concealed(&sent, f64::from(phase) / 2. + 0.25))
        .collect();
    let last = held.end as usize * 2 + 1;
    (
        phases.iter().sum::<usize>() as f64 / phases.len() as f64,
        phases.iter().copied().max().unwrap_or_default(),
        trace.sent[last].send_ms - trace.captured[last].device_qpc_ms,
    )
}

/// A model, not a listening test: no network, no jitter and no real device.
#[test]
fn a_modelled_hitch_conceals_less_and_changes_no_position() {
    // Mean and most packets concealed, and the last packet's delay in ms, before and after.
    for (held, before, after) in [
        (0..0, (0., 0, 0.), (0., 0, 0.)),
        // Two device periods read together, the first 10 ms late, then three.
        (100..101, (1., 2, 15.), (0., 0, 0.)),
        (100..102, (7., 8, 25.), (2., 2, 10.)),
    ] {
        assert_eq!(cost(held.clone(), false), before, "before, {held:?}");
        assert_eq!(cost(held.clone(), true), after, "after, {held:?}");
        let positions = |scheduled| -> Vec<u64> {
            let trace = stream(held.clone(), scheduled);
            trace.sent.iter().map(|sent| sent.position).collect()
        };
        assert_eq!(positions(true), positions(false));
        assert!(
            positions(true)
                .iter()
                .copied()
                .eq((0..400).map(|n| n * 240))
        );
    }
}
