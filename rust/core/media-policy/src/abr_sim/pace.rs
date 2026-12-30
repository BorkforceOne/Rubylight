//! Packet pacing in the loop: what each picture costs on a Wi-Fi link while [`AdaptivePacing`]
//! looks for the pace the link carries.
//!
//! The encoder always sends the same bitrate. Only the spacing of the packets changes, so a
//! row shows what the pacing controller alone does: the time a picture needs from the encoder
//! to its last packet, the time until the pace is back after a loss, and what was lost.
//! The link is the simulator's own ([`super::link`]). Everything is an integer and seeded, so
//! the table [`BASELINE`] is compared for equality. A change that moves a cell replaces the
//! table in the same commit and gives the reason for each row in its message.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::link::{Fate, Link, LinkCfg};
use crate::adaptive_pacing::{AdaptivePacing, Traffic};
use crate::network_pacing::{self, Pacer};
use crate::packet::VideoPacketizer;
use crate::performance::Block;

const BASELINE: &str = include_str!("pace.tsv");
const HEADER: &str = "scenario\tstart_kbps\tfirst_3s_us\tlast_10s_us\tmean_us\tback_ms\tlost_packets\tlost_pictures\tqueue_max_us\tend_kbps\tups\tdowns";

const FEC: usize = 20;
const PACKET_SIZE: usize = 1392;
/// The host's own route: 4/5 of gigabit Ethernet.
const ROUTE_BPS: u64 = 800_000_000;
/// The control loop looks at the pacing this often, and the client pings this often.
const TICK_US: u64 = 8_000;
const PING_US: u64 = 96_000;
/// The host's own ENet ping, whose smoothed round trip the controller reads.
const ENET_PING_US: u64 = 125_000;
/// From a picture's last packet to the host reading the client's report.
const FEEDBACK_US: u64 = 4_000;

struct Scenario {
    name: &'static str,
    seconds: u64,
    link: LinkCfg,
    /// Nothing sent in these milliseconds arrives: a scan, a roam, someone's microwave.
    outages: Vec<(u64, u64)>,
    /// The pace an earlier stream to this device carried, kbps.
    remembered: Option<u64>,
    kbps: u32,
    fps: u64,
    sizes: Vec<usize>,
}

impl Scenario {
    fn remembering(mut self, name: &'static str, kbps: u64) -> Self {
        self.name = name;
        self.remembered = Some(kbps);
        self
    }
}

/// Good 5 GHz Wi-Fi: 300 Mbps and 60 ms of queue in the access point.
fn good() -> LinkCfg {
    LinkCfg {
        capacity: vec![(0, 300_000)],
        buffer_ms: 60,
        base_delay_ms: 2,
        ..LinkCfg::default()
    }
}

/// What a Wi-Fi 7 handheld a few metres from its access point saw in eight one-minute
/// recordings on 22 December 2026: every five seconds the access point leaves the channel
/// about four times for up to 30 ms, 220 ms apart. The packets wait; none is lost.
fn scanning(seconds: u64) -> LinkCfg {
    LinkCfg {
        stalls: (1..=seconds / 5)
            .flat_map(|series| (0..4).map(move |n| series * 5_000 + n * 220))
            .map(|from| (from, from + 30))
            .collect(),
        ..good()
    }
}

fn every(period_ms: u64, length_ms: u64, seconds: u64) -> Vec<(u64, u64)> {
    (1..)
        .map(|n| n * period_ms)
        .take_while(|from| from + length_ms < seconds * 1_000)
        .map(|from| (from, from + length_ms))
        .collect()
}

fn all() -> Vec<Scenario> {
    let row = |name, seconds, link, outages| Scenario {
        name,
        seconds,
        link,
        outages,
        remembered: None,
        fps: 60,
        kbps: 50_000,
        sizes: Vec::new(),
    };
    let shallow = |kbps, buffer_ms| LinkCfg {
        capacity: vec![(0, kbps)],
        buffer_ms,
        ..good()
    };
    vec![
        row("wifi_first_stream", 30, good(), vec![]),
        row("", 30, good(), vec![]).remembering("wifi_next_stream", 200_000),
        // Half the airtime the memory of an earlier stream speaks of, deep and shallow queue.
        row("wifi_slow_deep", 30, shallow(100_000, 60), vec![]),
        row("", 30, shallow(100_000, 60), vec![]).remembering("wifi_slow_deep_stale", 200_000),
        row("wifi_slow_shallow", 60, shallow(100_000, 2), vec![]),
        row("", 60, shallow(100_000, 2), vec![]).remembering("wifi_slow_shallow_stale", 200_000),
        // The link's edge lies between twice and four times the bitrate.
        row("wifi_edge_150", 180, shallow(150_000, 1), vec![]),
        row("", 180, shallow(150_000, 1), vec![]).remembering("wifi_edge_150_next", 112_500),
        row("", 180, shallow(150_000, 1), vec![]).remembering("wifi_edge_150_stale", 140_000),
        row("wifi_one_loss", 60, good(), vec![(20_000, 20_060)]),
        row("wifi_loss_every_5s", 90, good(), every(5_000, 60, 90)),
        row("wifi_loss_every_12s", 120, good(), every(12_000, 60, 120)),
        row("wifi_loss_every_25s", 120, good(), every(25_000, 60, 120)),
        row(
            "wifi_worse_for_20s",
            90,
            LinkCfg {
                capacity: vec![(0, 300_000), (20_000, 90_000), (40_000, 300_000)],
                buffer_ms: 3,
                ..good()
            },
            vec![],
        ),
        row(
            "wifi_random_loss",
            60,
            LinkCfg {
                loss_ppm: 20,
                ..good()
            },
            vec![],
        ),
        row(
            "wifi_bursts",
            120,
            LinkCfg {
                burst_in_ppm: 5,
                burst_out_ppm: 40_000,
                burst_loss_ppm: 700_000,
                ..good()
            },
            vec![],
        ),
        // One loss soon after a step found the link's edge: not alone, so no quick return.
        row(
            "wifi_shallow_one_loss",
            120,
            shallow(160_000, 2),
            vec![(48_000, 48_060)],
        ),
        row("wifi_scans", 60, scanning(60), vec![]),
        row("", 60, scanning(60), vec![]).remembering("wifi_scans_next", 200_000),
        row(
            "wifi_scans_one_loss",
            90,
            scanning(90),
            vec![(23_000, 23_060)],
        ),
        // Four seconds of recorded picture sizes, two Wi-Fi clients. Loop
        // only the delta frames so large pictures can hit a confirmed step.
        Scenario {
            kbps: 28_000,
            fps: 120,
            sizes: sizes(include_str!("pace_120.txt")),
            ..row("wifi_variable_120", 600, shallow(84_000, 3), vec![])
        },
        Scenario {
            kbps: 60_000,
            sizes: sizes(include_str!("pace_60.txt")),
            ..row("wifi_variable_60", 600, shallow(180_000, 3), vec![])
        },
    ]
}

/// ENet's smoothed round trip in whole milliseconds, rounded up as the host sets it.
fn smoothed_ms(mean: Option<u64>, sample: u64) -> u64 {
    match mean {
        None => sample,
        Some(mean) if sample >= mean => mean + (sample - mean).div_ceil(8),
        Some(mean) => mean - (mean - sample).div_ceil(8),
    }
}

#[derive(Default)]
struct Mean {
    total: u64,
    count: u64,
}

impl Mean {
    fn add(&mut self, us: u64) {
        self.total += us;
        self.count += 1;
    }

    fn get(&self) -> u64 {
        self.total / self.count.max(1)
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Row {
    start_kbps: u64,
    /// Mean time from the encoder to the last packet, for complete ordinary pictures.
    first_3s_us: u64,
    last_10s_us: u64,
    mean_us: u64,
    /// From the end of the first outage until the pace, once it has dropped, is back at 95 % of
    /// what it was before; 99 999 when it never is.
    back_ms: u64,
    lost_packets: u64,
    lost_pictures: u64,
    queue_max_us: u64,
    end_kbps: u64,
    ups: u32,
    downs: u32,
}

impl Row {
    fn line(&self, name: &str) -> String {
        format!(
            "{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            self.start_kbps,
            self.first_3s_us,
            self.last_10s_us,
            self.mean_us,
            self.back_ms,
            self.lost_packets,
            self.lost_pictures,
            self.queue_max_us,
            self.end_kbps,
            self.ups,
            self.downs,
        )
    }
}

fn sizes(text: &str) -> Vec<usize> {
    text.split_whitespace()
        .map(|value| value.parse().unwrap())
        .collect()
}

fn run(sc: &Scenario) -> Row {
    let (kbps, fps) = (sc.kbps, sc.fps);
    let base = Instant::now();
    let at = |us: u64| base + Duration::from_micros(us);
    let us_of = |instant: Instant| instant.saturating_duration_since(base).as_micros() as u64;
    let period = Duration::from_nanos(1_000_000_000 / fps);
    let packetizer = VideoPacketizer {
        sequence: 0,
        frame: 1,
        iv_counter: 0,
        packet_size: PACKET_SIZE,
        fec_percent: FEC,
        min_fec: 2,
        key: None,
    };
    let datagram = PACKET_SIZE + 16;
    let wire = (datagram + network_pacing::overhead(false)) as u64;
    let needed = network_pacing::video_wire_rate_bps(&packetizer, kbps, period, false);
    let mut pacing = AdaptivePacing::new(true);
    pacing.set_wireless_unknown_link(true);
    if let Some(kbps) = sc.remembered {
        pacing.start_towards(kbps * 1_000);
    }
    let mut pacer = Pacer::new(base);
    let mut link = Link::new(sc.link.clone(), 0x5041_4345);
    let mut traffic = Traffic::default();
    let mut reports: VecDeque<(u64, u32, Block)> = VecDeque::new();
    let (mut first, mut last, mut all) = (Mean::default(), Mean::default(), Mean::default());
    let mut row = Row {
        start_kbps: 0,
        first_3s_us: 0,
        last_10s_us: 0,
        mean_us: 0,
        back_ms: 0,
        lost_packets: 0,
        lost_pictures: 0,
        queue_max_us: 0,
        end_kbps: 0,
        ups: 0,
        downs: 0,
    };
    let outage = sc.outages.first().copied();
    let (mut before_outage, mut dropped, mut back) = (0, false, None);
    let mut rtt_ms = None;
    let end_us = sc.seconds * 1_000_000;
    let mut next_tick = 0;
    let frames = sc.seconds * fps;
    for index in 0..frames {
        let frame_us = index * 1_000_000 / fps;
        // The control loop up to this picture: reports, pings and the pacing decision.
        while next_tick <= frame_us {
            let now = next_tick;
            next_tick += TICK_US;
            let last_sent = index.checked_sub(1).map(|frame| frame as u32 + 1);
            while reports.front().is_some_and(|(due, ..)| *due <= now) {
                let (_, frame, block) = reports.pop_front().unwrap();
                pacing.on_block(frame, last_sent.unwrap_or(0), period, block);
            }
            if now % PING_US == 0 {
                pacing.on_ping(at(now), &[4, 0, 0, 0, 0, 0, 0, 0]);
            }
            if now % ENET_PING_US < TICK_US {
                let us = 2 * link.base_delay_us() + link.wait_us(now);
                rtt_ms = Some(smoothed_ms(rtt_ms, us.div_ceil(1_000)));
            }
            let rtt = Duration::from_millis(rtt_ms.unwrap_or(0));
            if let Some(step) = pacing.tick_step(at(now), traffic, last_sent, period, kbps, rtt) {
                row.ups += u32::from(step.new_bps > step.old_bps);
                row.downs += u32::from(step.new_bps < step.old_bps);
            }
        }
        let frame = index as u32 + 1;
        let keyframe = index == 0;
        let bps = if keyframe {
            // A recovery picture leaves at the previewed pace, as the sender sends it.
            pacing.rate(ROUTE_BPS, needed, kbps);
            pacing.preview_rate(ROUTE_BPS, needed, kbps)
        } else {
            pacing.rate(ROUTE_BPS, needed, kbps)
        };
        if index == 1 {
            row.start_kbps = bps / 1_000;
        }
        if let Some((from, to)) = outage {
            if frame_us < from * 1_000 {
                before_outage = bps;
            } else if back.is_none() && frame_us >= to * 1_000 {
                if bps * 100 < before_outage * 95 {
                    dropped = true;
                } else if dropped {
                    back = Some(frame_us / 1_000 - to);
                }
            }
        }
        let payload = if sc.sizes.is_empty() {
            (u64::from(kbps) * 125 / fps) as usize * if keyframe { 4 } else { 1 }
        } else if keyframe {
            sc.sizes[0]
        } else {
            sc.sizes[1 + (index as usize - 1) % (sc.sizes.len() - 1)]
        };
        let per_batch = (network_pacing::batch_payload_limit(bps, datagram, false, 64 * 1024)
            / datagram)
            .clamp(1, 64);
        let mut complete = true;
        let mut finished = frame_us;
        let mut now = frame_us.max(us_of(pacer.due()));
        for (data, parity) in packetizer.block_layout(payload) {
            let (mut got, mut got_data) = (0, 0);
            let mut packet = 0;
            while packet < data + parity {
                now = now.max(us_of(pacer.due()));
                let count = per_batch.min(data + parity - packet);
                for i in packet..packet + count {
                    let fate = link.offer(now, wire);
                    row.queue_max_us = row.queue_max_us.max(link.queue_us(now));
                    let hidden = sc
                        .outages
                        .iter()
                        .any(|&(from, to)| (from * 1_000..to * 1_000).contains(&now));
                    match fate {
                        Fate::Arrived(us) if !hidden => {
                            finished = finished.max(us);
                            got += 1;
                            got_data += usize::from(i < data);
                        }
                        _ => row.lost_packets += 1,
                    }
                }
                pacer.sent(at(now), count * datagram, count, false, bps);
                traffic.packets += count as u64;
                packet += count;
            }
            if got < data {
                complete = false;
                reports.push_back((now + FEEDBACK_US, frame, Block::Unrecoverable));
            } else if got_data < data {
                reports.push_back((
                    now + FEEDBACK_US,
                    frame,
                    Block::Recovered {
                        lost: (data - got_data) as u16,
                        data: data as u16,
                    },
                ));
            }
        }
        traffic.frames += 1;
        traffic.bytes += payload as u64;
        if !complete {
            row.lost_pictures += 1;
        } else if !keyframe {
            all.add(finished - frame_us);
            if frame_us < 3_000_000 {
                first.add(finished - frame_us);
            }
            if frame_us >= end_us - 10_000_000 {
                last.add(finished - frame_us);
            }
        }
        row.end_kbps = bps / 1_000;
    }
    row.first_3s_us = first.get();
    row.last_10s_us = last.get();
    row.mean_us = all.get();
    row.back_ms = if dropped { back.unwrap_or(99_999) } else { 0 };
    row
}

fn table() -> String {
    let mut out = String::from(HEADER);
    for sc in all() {
        out.push('\n');
        out.push_str(&run(&sc).line(sc.name));
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every cell, compared for equality. `ABR_SIM_BLESS=1` rewrites the file; a failure prints
    /// the whole new table, for a machine whose files are out of reach.
    #[test]
    fn the_pacing_table_is_what_todays_controller_does() {
        let got = table();
        if std::env::var("ABR_SIM_BLESS").is_ok_and(|v| v != "0") {
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/abr_sim/pace.tsv");
            std::fs::write(path, &got).expect("rewrite the pacing table");
            return;
        }
        let same = BASELINE.lines().eq(got.lines());
        assert!(
            same,
            "the pacing table moved; replace it deliberately and say why:\n{got}"
        );
    }

    #[test]
    fn a_pacing_run_is_reproducible() {
        for sc in all() {
            assert_eq!(run(&sc), run(&sc), "{}", sc.name);
        }
    }
}
