//! Shared test harness and fixtures for link-rate adaptation tests.

use std::time::{Duration, Instant};

use super::sim::*;
use super::*;

const PERIOD_MS: u64 = 17;
const PACKETS: u32 = 100;
const WIRE_BYTES: u32 = 112_600;

fn stream(kbps: u32) -> Negotiated {
    Negotiated {
        bitrate_kbps: kbps,
        ..Default::default()
    }
}

fn status(frame: u32, received: u16, parity_lost: u16) -> Status {
    Status {
        frame,
        highest_received: 0,
        next_contiguous: 0,
        missing_before_highest: 0,
        data: 80,
        parity: 16,
        received_data: received,
        received_parity: 16 - parity_lost,
        percentage: 20,
        block: 0,
        blocks: 1,
    }
}

/// A frame the client could not rebuild.
fn unrecoverable(lr: &mut LinkRate, frame: u32, now: Instant) {
    lr.on_status(&status(frame, 60, 0), now);
    lr.on_unrecoverable(frame, false, now);
}

/// A keyframe the client could not rebuild, sent just now.
fn lost_keyframe(lr: &mut LinkRate, frame: u32, now: Instant) {
    lr.on_keyframe_sent(frame, now);
    lr.on_status(&status(frame, 60, 0), now);
    lr.on_unrecoverable(frame, true, now);
}

/// A frame that lost `missing` packets, all of them repaired by FEC.
fn repaired(lr: &mut LinkRate, frame: u32, missing: u16, now: Instant) {
    lr.on_status(&status(frame, 80, missing), now);
}

/// A 60 fps host: one frame every 17 ms, a tick every 8 ms and a ping every
/// 100 ms, one millisecond at a time.
struct Rig {
    lr: LinkRate,
    base: Instant,
    ms: u64,
    frame: u32,
    kbps: u32,
    rtt: Duration,
    /// Up to this many milliseconds are added to `rtt` at every tick.
    rtt_jitter_ms: u64,
    /// False while the picture is static.
    busy: bool,
    /// The share of its bitrate the picture needs, in percent: a calm one
    /// sends a fraction of what the encoder may.
    picture_percent: u64,
    changes: Vec<(u64, Change)>,
}

impl Rig {
    fn new(kbps: u32) -> Self {
        Self::with(LinkRate::new(true, &stream(kbps), 0, 20), kbps)
    }
    fn with(lr: LinkRate, kbps: u32) -> Self {
        Self {
            lr,
            base: Instant::now(),
            ms: 0,
            frame: 0,
            kbps,
            rtt: Duration::from_millis(20),
            rtt_jitter_ms: 0,
            busy: true,
            picture_percent: 100,
            changes: Vec::new(),
        }
    }
    fn now(&self) -> Instant {
        self.base + Duration::from_millis(self.ms)
    }
    /// Runs `ms` milliseconds; `each` sees every frame right after it is sent.
    fn run(&mut self, ms: u64, mut each: impl FnMut(&mut LinkRate, u32, Instant)) {
        for _ in 0..ms {
            self.ms += 1;
            let now = self.now();
            if self.ms.is_multiple_of(PERIOD_MS) {
                self.frame = self.frame.wrapping_add(1);
                // The encoder follows its bitrate, so the frames shrink with it.
                let share = |full: u32| {
                    u64::from(full) * u64::from(self.kbps) / 40_000 * self.picture_percent / 100
                };
                let bytes = share(WIRE_BYTES) as u32;
                let packets = share(PACKETS).max(1) as u32;
                self.lr.on_sent(self.frame, packets, bytes, now);
                each(&mut self.lr, self.frame, now);
            }
            if self.ms.is_multiple_of(100) {
                self.lr.on_ping(now, &[4, 0, 0, 0, 0, 0, 0, 0]);
            }
            if self.ms.is_multiple_of(8)
                && let Some(kbps) = self.lr.tick(
                    now,
                    self.rtt
                        + Duration::from_millis(
                            self.ms.wrapping_mul(2_654_435_761) % (self.rtt_jitter_ms + 1),
                        ),
                    20,
                    Duration::from_micros(16_667),
                    self.kbps,
                    self.busy,
                )
            {
                self.kbps = kbps;
            }
            if let Some(change) = self.lr.take_change() {
                self.changes.push((self.ms, change));
            }
        }
    }
    fn clean(&mut self, ms: u64) {
        self.run(ms, |_, _, _| {});
    }
    /// Three unrecoverable frames in a row.
    fn lose_three(&mut self) {
        let mut left = 3;
        self.run(PERIOD_MS * 3 + 1, |lr, frame, now| {
            if left > 0 {
                left -= 1;
                unrecoverable(lr, frame, now);
            }
        });
    }
    fn kinds(&self) -> Vec<ChangeKind> {
        self.changes.iter().map(|(_, c)| c.kind).collect()
    }
    fn cuts(&self) -> usize {
        self.kinds()
            .iter()
            .filter(|k| **k == ChangeKind::StepDown)
            .count()
    }
}
/// The 2026-10-24 `wifi` arm (150 Mbit/s, 3 +/- 2 ms delay, 0.5 % loss, HEVC
/// 1080p60 at 14,988 kbps, 20 % FEC) from `host-samples.jsonl`: about 38 packets
/// a frame. A frame leaves the host in under a millisecond and the +/- 2 ms
/// jitter then puts its packets in an almost random order, so the client
/// rebuilds a block when its 32nd packet is in and reports it with parity in
/// and data still on the way: 17.7 % "missing" in the log, so nearly every
/// frame was reported. The old controller cut to the 2,415 kbps floor within
/// seven seconds (15 changes).
///
/// Modelled here as it is: a random arrival order per block, 0.5 % of packets
/// lost, a report at the 32nd arrival unless all 32 data packets came first.
/// One block of the `wifi` arm as the client reports it (see the test below):
/// data 32 + `parity` in a random arrival order, `loss_permille` of the packets
/// lost, a report at the 32nd arrival unless all 32 data packets came first.
/// `queued` more data packets than that were still behind a queue when parity
/// made up for them. Returns whether the block was reported.
fn wifi_block(
    seed: &mut u64,
    lr: &mut LinkRate,
    frame: u32,
    parity_shards: u16,
    loss_permille: u64,
    queued: u16,
    now: Instant,
) -> bool {
    let mut random = || {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    };
    let mut order: Vec<u16> = (0..32 + parity_shards).collect();
    for i in (1..order.len()).rev() {
        order.swap(i, (random() % (i as u64 + 1)) as usize);
    }
    let (mut data, mut parity) = (0u16, 0u16);
    let mut report = None;
    for index in order {
        if random() % 1000 < loss_permille {
            continue;
        }
        if index < 32 {
            data += 1;
        } else {
            parity += 1;
        }
        if data + parity == 32 {
            report = Some((data, parity));
            break;
        }
    }
    let (data, parity) = report.unwrap_or((data, parity));
    // A block whose data all came first needs no report.
    if data == 32 {
        return false;
    }
    let (data, parity) = (
        data.saturating_sub(queued),
        (parity + queued).min(parity_shards),
    );
    lr.on_status(
        &Status {
            frame,
            highest_received: 31 + parity_shards,
            next_contiguous: 0,
            missing_before_highest: 32 + parity_shards - data - parity,
            data: 32,
            parity: parity_shards,
            received_data: data,
            received_parity: parity,
            percentage: (u32::from(parity_shards) * 100 / 32) as u8,
            block: 0,
            blocks: 1,
        },
        now,
    );
    true
}
/// A 1080p60 PyroWave stream with record framing.
fn pyrowave(kbps: u32) -> Negotiated {
    Negotiated {
        codec: 3,
        pyrowave_records: true,
        width: 1920,
        height: 1080,
        fps: 60,
        ..stream(kbps)
    }
}
const PERIOD: Duration = Duration::from_micros(16_667);

impl Rig {
    fn probes(&self) -> usize {
        self.changes
            .iter()
            .filter(|(_, c)| c.kind == ChangeKind::Probe)
            .count()
    }
    /// Runs until one more probe was issued; returns it. Repeated failures
    /// at one rate wait up to [`RETRY_MAX`] for a retry.
    fn until_probe(&mut self) -> Change {
        let seen = self.probes();
        for _ in 0..36_000 {
            self.clean(10);
            if self.probes() > seen {
                return self.last(ChangeKind::Probe).unwrap();
            }
        }
        panic!("no probe in 360 s: {:?}", self.kinds());
    }
    fn last(&self, kind: ChangeKind) -> Option<Change> {
        self.changes
            .iter()
            .rev()
            .find(|(_, c)| c.kind == kind)
            .map(|(_, c)| *c)
    }
}
fn q(mut link: Link, ms: f64) -> Link {
    link.queue_ms = ms;
    link
}

fn gilbert(mbps: f64, enter: f64, leave: f64, loss: f64) -> Link {
    let mut link = Link::constant(mbps);
    link.burst = Some((enter, leave, loss));
    link
}

fn lossy(mut link: Link, share: f64) -> Link {
    link.random_loss = share;
    link
}
/// A 33 Mbps stream whose picture needs `percent` of it, three seconds in.
fn calm(percent: u64) -> Rig {
    let mut rig = Rig::new(33_000);
    rig.picture_percent = percent;
    rig.busy = false;
    rig.clean(3_000);
    rig
}

mod calm_picture;
mod cuts_and_pyrowave;
mod evidence;
mod latch_watch;
mod learned_ceiling;
mod probing;
mod progress;
mod sim_probing;
mod sim_pyrowave;
mod standing_queue;

#[test]
fn startup_failures_outlast_the_pacing_change_but_a_gap_does_not() {
    // At 60 fps a 60 ms interruption loses at most four full frames.
    // Repeated reports from several blocks of one picture still count once.
    for (first, last, expected) in [(0, 0, 0), (5, 8, 0), (2, 10, 0), (4, 13, 0), (4, 17, 1)] {
        let mut rig = Rig::new(40_000);
        rig.run(450, |lr, frame, now| {
            if frame == 1 {
                lost_keyframe(lr, frame, now);
                lr.on_latch(now, true, true);
            } else if (first..=last).contains(&frame) {
                for _ in 0..4 {
                    lr.on_status(&status(frame, 20, 12), now);
                    lr.on_startup_loss(&status(frame, 20, 12), now);
                }
            }
        });
        assert_eq!(rig.cuts(), expected, "frames {first}..={last}");
        if expected > 0 {
            assert!(rig.changes[0].0 < 350);
            assert_eq!(rig.changes[0].1.reason, "unrecoverable_frames");
            assert!(rig.kbps <= 24_000);
        } else {
            assert_eq!(rig.kbps, 40_000);
            assert!(rig.lr.fence_at().unwrap() > rig.now());
        }
    }
}

#[test]
fn startup_requires_a_majority_of_distinct_pictures_and_obeys_the_cut_fence() {
    for step in [1, 3] {
        let mut rig = Rig::new(40_000);
        rig.run(490, |lr, frame, now| {
            if frame.is_multiple_of(step) {
                lr.on_status(&status(frame, 10, 14), now);
                lr.on_startup_loss(&status(frame, 10, 14), now);
            }
        });
        assert_eq!(rig.cuts(), usize::from(step == 1));
    }
}

#[test]
fn the_opening_cut_uses_packet_receipts_only_for_sustained_severe_overload() {
    // All of these pictures fail. At 60% delivery the ordinary half cut
    // remains deep enough. At 30% even half is still far too much.
    for (received, min, max) in [
        (60, 16_000, 22_000),
        (30, 8_000, 12_000),
        (1, 8_000, 12_000),
    ] {
        let mut rig = Rig::new(40_000);
        rig.run(440, |lr, frame, now| {
            let report = Status {
                data: 84,
                ..status(frame, received, 16)
            };
            lr.on_status(&report, now);
            lr.on_startup_loss(&report, now);
        });
        assert_eq!(rig.cuts(), 1);
        assert!(
            (min..=max).contains(&rig.kbps),
            "{received} {:?}",
            rig.changes
        );
        if received == 30 {
            assert_eq!(rig.changes[0].1.delivered_kbps, 15_896);
        }
    }
}

#[test]
fn measured_start_uses_one_wire_budget_then_climbs_to_the_full_ceiling() {
    let mut rig = Rig::new(40_000);
    let at = rig.now();
    let period = Duration::from_micros(16_667);
    rig.lr.start_measured(at, 15_000, 20, period);
    let change = rig.lr.take_change().unwrap();
    assert_eq!(change.reason, "rate_check");
    assert_eq!(change.delivered_kbps, 15_000);
    assert_eq!(rig.lr.current, 15_000_000);
    assert_eq!(rig.lr.bad, Some(15_000_000));
    assert_eq!(rig.lr.ceiling_kbps(), 40_000);
    assert_eq!(rig.lr.learned_bps(), 0);
    assert_eq!(
        rig.lr.budget().encoder_kbps(15_000_000, 40_000, 20, period),
        change.to_kbps
    );
    rig.kbps = change.to_kbps;
    rig.clean(2_100);
    assert!(rig.lr.current > 15_000_000 && rig.lr.current < 15_000_000 * 9 / 8);
    assert_eq!(rig.lr.bad, Some(15_000_000));
    rig.clean(60_000);
    assert_eq!(rig.lr.bad, None);
    assert_eq!(rig.lr.state(), State::Full);
    assert_eq!(rig.lr.ceiling_kbps(), 40_000);
}

#[test]
fn no_seed_after_a_picture_or_client_takeover_or_on_a_link_that_fits() {
    for case in 0..4 {
        let mut rig = Rig::new(40_000);
        let at = rig.now();
        match case {
            0 => rig.lr.client_takeover(),
            1 => rig.lr.on_sent(1, PACKETS, WIRE_BYTES, at),
            _ => {}
        }
        let delivered = [9000, 9000, 0, 90_000][case];
        rig.lr
            .start_measured(at, delivered, 20, Duration::from_micros(16_667));
        assert!(rig.lr.take_change().is_none());
    }
}

#[test]
fn measured_start_does_not_confirm_a_busy_but_underfilled_step_or_a_lone_burst() {
    let mut rig = Rig::new(21_615);
    rig.lr.start_measured(rig.now(), 9_000, FEC, PERIOD);
    rig.kbps = rig.lr.take_change().unwrap().to_kbps;
    let seed = rig.lr.current;
    rig.busy = false;
    rig.picture_percent = 15;
    rig.clean(10_000);
    assert_eq!(rig.lr.current, seed);
    rig.busy = true;
    rig.picture_percent = 70;
    rig.clean(1_200);
    let first = rig.lr.current;
    assert!(first > seed);
    assert_eq!(rig.lr.good, seed);
    assert_eq!(rig.lr.bad, Some(seed));
    // One large key can lift a two-second average above the measured
    // edge while most of the picture still costs less than that.
    rig.picture_percent = 95;
    rig.clean(800);
    rig.picture_percent = 300;
    rig.clean(85);
    rig.picture_percent = 95;
    rig.clean(500);
    assert!(rig.lr.current > first);
    assert_eq!(rig.lr.good, seed);
    assert_eq!(rig.lr.bad, Some(seed));
    rig.lose_three();
    rig.clean(150);
    assert!(rig.lr.current <= seed);
}

#[test]
fn measured_start_needs_feedback_for_each_raise_and_low_delay_throughout() {
    let mut rig = Rig::new(21_615);
    rig.lr.start_measured(rig.now(), 9_000, FEC, PERIOD);
    rig.kbps = rig.lr.take_change().unwrap().to_kbps;
    rig.clean(2_100);
    let step = rig.lr.current;
    rig.picture_percent = 125;
    rig.rtt += Duration::from_millis(12);
    rig.clean(400);
    assert_eq!(rig.lr.current, step);
    rig.clean(350);
    assert!(rig.lr.current < step);
    assert_eq!(rig.lr.learned_bps(), 0);
    assert_eq!(rig.changes.last().unwrap().1.reason, "queue");
    assert_eq!(rig.cuts(), 0);

    let mut rig = Rig::new(21_615);
    rig.lr.start_measured(rig.now(), 9_000, FEC, PERIOD);
    rig.kbps = rig.lr.take_change().unwrap().to_kbps;
    rig.picture_percent = 140;
    rig.clean(3_500);
    assert_eq!(rig.lr.bad, None);
    let raised = rig.lr.current;
    // The last ping is still fresh, but it predates the new step.
    rig.lr.last_ping = rig.lr.raised_at;
    rig.lr.advance(rig.now() + PROBE_EVERY, true, FEC, PERIOD);
    assert_eq!(rig.lr.current, raised);
}

#[test]
fn measured_start_keeps_an_underfilled_climb_slow_but_can_outlive_the_check() {
    let mut rig = Rig::new(21_615);
    rig.lr.start_measured(rig.now(), 9_000, FEC, PERIOD);
    rig.kbps = rig.lr.take_change().unwrap().to_kbps;
    rig.picture_percent = 25;
    rig.clean(10_000);
    assert_eq!(rig.lr.good, 9_000_000);
    assert_eq!(rig.lr.bad, Some(9_000_000));
    let probes: Vec<_> = rig.changes.iter().map(|(ms, _)| *ms).collect();
    assert!(probes.windows(2).all(|p| p[1] - p[0] >= 500));
    assert!(probes.windows(2).any(|p| p[1] - p[0] >= 2_000));
    rig.clean(75_000);
    assert_eq!(rig.lr.bad, None);
    assert_eq!(rig.kbps, 21_615);
}

#[test]
fn measured_start_recovers_on_a_faster_link_with_keyframes_and_triple_size_bursts() {
    // Sim varies picture sizes, sends a large first key and triples
    // the frame every two seconds. Include the two-frame encoder lag.
    for noisy in [false, true] {
        let mut sim = Sim::new(Link::constant(50.), 21_615, 6.);
        sim.start_measured(9_000);
        if noisy {
            sim.link.random_loss = 0.01;
            let mut rng = Rng::new(322);
            sim.run_with_jitter(55., || rng.next() * 0.005);
        } else {
            sim.run(55.);
        }
        let at = sim.reaches(0., 21_615).unwrap_or(f64::MAX);
        assert!(at < 16., "{at} s with noise={noisy}");
        assert_eq!(sim.frame_loss(0., 55.), 0.);
        assert!(sim.mean_wire_bps(40., 55.) > 25e6);
    }
}

#[test]
fn a_burst_after_a_noisy_measured_start_does_not_restore_the_opening_rate() {
    fn burst(measured: bool) -> (u32, u64) {
        let mut rig = Rig::new(50_000);
        if measured {
            rig.lr.start_measured(rig.now(), 9_000, FEC, PERIOD);
            rig.kbps = rig.lr.take_change().unwrap().to_kbps;
        }
        rig.rtt_jitter_ms = 5;
        rig.run(30_000, |lr, frame, at| {
            if frame.is_multiple_of(59) {
                repaired(lr, frame, 1, at);
            }
        });
        assert_eq!(rig.kbps, 50_000);
        if measured {
            assert_eq!(rig.lr.bad, Some(9_000_000));
        }
        let before = rig.ms;
        rig.lose_three();
        rig.clean(200);
        let low = rig.kbps;
        while rig.kbps < 45_000 && rig.ms < before + 30_000 {
            rig.clean(100);
        }
        assert!(rig.kbps >= 45_000);
        (low, rig.ms - before)
    }
    let old = burst(false);
    let new = burst(true);
    assert!(new.0 >= old.0 && new.1 <= old.1, "{old:?} -> {new:?}");
}

#[test]
fn lost_key_during_a_measured_start_cannot_hide_behind_the_pacing_fence() {
    // 15 Mbps, 1080p120. A step at 7.392 s, losses 918–929 including
    // key 924, pacing latch at 8.095 s, then 962–982 by 8.56 s.
    // Previously another raise at 8.875 s preceded a 1.5 s freeze.
    let mut rig = Rig::new(21_615);
    rig.lr.start_measured(rig.now(), 15_000, FEC, PERIOD);
    rig.kbps = rig.lr.take_change().unwrap().to_kbps;
    rig.ms = 7_391;
    rig.frame = 881;
    rig.clean(609);
    assert!(rig.lr.pending[0].is_some());
    let trial = rig.kbps;
    for (first, last, ms) in [(918, 929, 8_095), (962, 982, 8_560)] {
        rig.ms = ms;
        let now = rig.now();
        for f in first..=last {
            rig.lr.on_sent(f, PACKETS, WIRE_BYTES, now);
            if f == 924 {
                lost_keyframe(&mut rig.lr, f, now);
            } else {
                unrecoverable(&mut rig.lr, f, now);
            }
        }
        if first == 918 {
            rig.lr.on_latch(now, true, true);
            rig.frame = last;
            rig.clean(450);
        }
    }
    rig.frame = 982;
    rig.clean(535);
    assert!(rig.kbps <= trial);
    assert_eq!(
        rig.changes
            .iter()
            .filter(|(_, c)| c.kind == ChangeKind::Probe)
            .count(),
        1
    );
}

#[test]
fn a_failed_measured_start_probe_counts_as_the_first_cut_if_loss_continues() {
    // At full load jitter still leaves the latest step open. A rollback
    // alone cannot fit the new 25 Mbps path. Count packets actually sent
    // after the next loss report, including FEC and the encoder lag.
    for (queue_ms, deadline) in [(50., 41.), (300., 42.2)] {
        let mut link = Link::step(100., 25., 40., 60.);
        link.queue_ms = queue_ms;
        let mut sim = Sim::new(link, 50_000, 7.5);
        sim.start_measured(9_000);
        let mut rng = Rng::new(322);
        sim.run_with_jitter(deadline + 0.35, || rng.next() * 0.005);
        assert!(sim.mean_wire_bps(39., 40.) > 60e6);
        let sent = sim.mean_wire_bps(deadline, deadline + 0.35);
        assert!(sent <= 25e6, "{sent} bps with a {queue_ms} ms queue");
    }
}

#[test]
fn only_network_loss_on_a_measured_start_probe_counts_as_a_cut() {
    for host_only in [true, false] {
        let mut rig = Rig::new(40_000);
        rig.lr.start_measured(rig.now(), 15_000, FEC, PERIOD);
        rig.kbps = rig.lr.take_change().unwrap().to_kbps;
        rig.clean(2_100);
        assert!(rig.lr.pending[0].is_some());
        if host_only {
            rig.run(PERIOD_MS * 3, |lr, frame, now| lr.on_send_loss(frame, now));
        } else {
            rig.lose_three();
        }
        rig.clean(200);
        assert_eq!(rig.changes.last().unwrap().1.kind, ChangeKind::ProbeFailed);
        assert_eq!(rig.lr.last_cut.is_some(), !host_only);
    }
}
