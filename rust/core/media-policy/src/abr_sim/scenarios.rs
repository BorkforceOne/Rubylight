//! The simulator's scenario table: recorded links and modelled cases, each sized from the
//! reading or field note named beside it.
//!
//! Adapted from Punktfunk's `abr/sim/scenarios.rs` (<https://github.com/punktfunk/punktfunk>,
//! Copyright (c) 2026 unom - Enrico Bühler, used under the MIT license); modified for Rubylight
//! in 2026: Rubylight's stream shapes and the link cases its own controller notes describe.

use super::link::{LinkCfg, MOBILE, RESTAURANT};
use super::{ContentPhase, Scenario, StreamCfg};

/// Where chance decides most.
pub(super) const NOISY: [&str; 5] = [
    "limited_100mbps_tiny_queue_60fps",
    "wifi_three_neighbours_upload_60fps",
    "limited_25mbps_480fps",
    "shared_100mbps_download_480fps",
    "wifi_three_neighbours_upload_480fps",
];

/// Every scenario, in baseline order.
pub(super) fn all() -> Vec<Scenario> {
    let mut all = recorded();
    all.extend([60, 480].into_iter().flat_map(shared_and_slow));
    all.extend(known_trouble());
    all
}

/// A home router's 50 ms of queue.
fn wired(kbps: u32) -> LinkCfg {
    LinkCfg {
        capacity: vec![(0, kbps)],
        base_delay_ms: 2,
        ..LinkCfg::default()
    }
}

/// Two antennas on 80 MHz close to the access point, which keeps 1000 packets.
fn air(neighbours: usize) -> LinkCfg {
    LinkCfg {
        buffer_ms: 2_000,
        buffer_kib: 1_440,
        neighbours: Some(neighbours),
        ..wired(1_201_000)
    }
}

/// 119 Mbps wanted, which leaves the repair packets of a 150 Mbps setting.
fn scenario(name: &str, fps: u32, link: LinkCfg) -> Scenario {
    Scenario {
        name: format!("{name}_{fps}fps").leak(),
        seed: 0x52_5900,
        duration_ms: 30_000,
        // Three quarters of the link, a fifth of that for repair.
        achievable_kbps: link.capacity[0].1 * 3 / 5,
        recover_from_ms: 0,
        link,
        stream: StreamCfg {
            requested_kbps: 119_000,
            fps,
            feedback_ms: 8,
            ..StreamCfg::default()
        },
    }
}

fn wifi(name: &str, fps: u32, link: LinkCfg) -> Scenario {
    let mut sc = scenario(name, fps, link);
    sc.stream.wireless = true;
    sc.achievable_kbps = sc.stream.requested_kbps;
    sc
}

/// Links that hold less than the stream wants, or carry others too, at one frame rate. Each
/// is here because it moves when a controller breaks in a way the others do not show. The stream
/// asks for 119 Mbps, what the host makes of a setting of 150.
fn shared_and_slow(fps: u32) -> Vec<Scenario> {
    let scenario = |name: &str, link: LinkCfg| scenario(name, fps, link);
    let wifi = |name: &str, link: LinkCfg| wifi(name, fps, link);
    // From New York to Los Angeles and back.
    let mut far = wired(100_000);
    far.base_delay_ms = 35;
    // An Android TV box (nightjar#268).
    let mut small = scenario("device_256kib_buffer", wired(1_000_000));
    (small.stream.requested_kbps, small.achievable_kbps) = (40_000, 40_000);
    small.stream.recv_buf_kib = 256;
    // A TV box's 100 Mbps port behind a small switch.
    let mut switch = wired(100_000);
    switch.buffer_kib = 64;
    // The router's queue keeps its bytes when the link slows, and so takes longer to empty.
    let mut drop = wired(100_000);
    (drop.buffer_ms, drop.buffer_kib) = (1_000, 610);
    drop.capacity = vec![(0, 100_000), (10_000, 40_000), (15_000, 100_000)];
    let mut drop = scenario("drop_100_to_40mbps", drop);
    (drop.duration_ms, drop.recover_from_ms) = (60_000, 15_000);
    let mut steady = wired(100_000);
    steady.cross = Some((3_000, 30_000));
    let mut download = wired(100_000);
    download.downloads = 1;
    let mut two = scenario("shared_100mbps_two_streams", wired(100_000));
    two.stream.count = 2;
    let leaves = |who| LinkCfg {
        stalls: pauses(who, 30_000),
        ..air(0)
    };
    let mut swings = air(0);
    (swings.capacity, swings.swings) = (vec![(0, 200_000)], Some(RESTAURANT));
    let mut far = scenario("limited_100mbps_70ms_away", far);
    far.stream.away = true;
    // A cable line's upload, by the standard (RFC 8034): the modem drops packets to keep 10 ms of
    // queue, of the 250 it had without (Comcast's modems, arXiv 2107.13968). 35 Mbps is
    // assumed, and 20 ms each way, here and for the boost.
    let mut short = wired(35_000);
    (short.short_queue, short.buffer_ms, short.base_delay_ms) = (true, 250, 20);
    let mut short = scenario("cable_35mbps_short_queue", short);
    short.stream.away = true;
    // A line with a "speed boost": half as fast again, as most cable downloads were in 2011
    // (Sundaresan et al., SIGCOMM 2011), here for 10 MB. A short burst says 150 Mbps; 100 last.
    let mut boost = wired(100_000);
    (boost.boost, boost.base_delay_ms) = (Some((150_000, 10_000_000)), 20);
    let mut boost = scenario("limited_100mbps_speed_boost", boost);
    boost.stream.away = true;
    // `limited_100mbps` for a client that gets its packets in bundles. Assumed as long as the
    // longest turn on Wi-Fi: a worst case. With congestion control, which goes by when they arrive;
    // `limited_100mbps` runs without, so the two differ by more than the bundles.
    let mut bundles = wired(100_000);
    bundles.bundle_us = 5_484;
    let mut bundles = scenario("limited_100mbps_bundled_arrivals", bundles);
    bundles.stream.congestion = true;
    vec![
        scenario("limited_25mbps", wired(25_000)),
        scenario("limited_100mbps", wired(100_000)),
        scenario("limited_100mbps_tiny_queue", switch),
        drop,
        scenario("shared_100mbps_steady_traffic", steady),
        scenario("shared_100mbps_download", download),
        two,
        wifi("wifi_neighbour_downloads", air(1)),
        wifi("wifi_three_neighbours_upload", air(3)),
        wifi("wifi_laptop_pauses", leaves("laptop")),
        wifi("wifi_tv_pauses", leaves("tv")),
        wifi("wifi_restaurant_swings", swings),
        far,
        small,
        short,
        boost,
        bundles,
    ]
}

/// What once cut a stream that had room or held up one that had none.
fn known_trouble() -> Vec<Scenario> {
    // The Wi-Fi of 2026-10-24: 3 ms, 2 more or less by chance, and 0.5 % loss. Repair packets
    // overtook data, which counted as lost, and a clean stream fell to its lowest bitrate.
    let mut link = air(0);
    (link.strays_us, link.loss_ppm) = (4_000, 5_000);
    let mut overtaking = wifi("wifi_packets_overtake", 60, link);
    (overtaking.stream.requested_kbps, overtaking.achievable_kbps) = (150_000, 150_000);
    // From Wi-Fi to mobile data, or into a VPN: the round trip grows from 4 to 40 ms, which is no
    // queue (4f911a9ab1).
    let mut link = wired(300_000);
    link.moves = Some((10_000, 20));
    let mut longer = scenario("way_becomes_18ms_longer", 60, link);
    (longer.stream.requested_kbps, longer.achievable_kbps) = (50_000, 50_000);
    // H.264 on AMD sends 14 Mbps of noise at 1080p60 however little it is asked for. The link
    // carries that with a fifth for repair, and not with half.
    let mut lowest = scenario("encoder_lowest_14mbps_on_20mbps", 60, wired(20_000));
    (lowest.stream.requested_kbps, lowest.stream.lowest_kbps) = (30_000, 14_000);
    // `limited_100mbps` for a client that only asks for repairs.
    let mut silent = scenario("limited_100mbps_no_reports", 60, wired(100_000));
    silent.stream.reports = false;
    // `limited_100mbps_tiny_queue` for a client that tells its port's speed, as Nightjar does:
    // the host paces to that and starts with half the repair.
    let mut link = wired(100_000);
    link.buffer_kib = 64;
    let mut port = scenario("limited_100mbps_port_told", 60, link);
    port.stream.port_mbps = 100;
    // `wifi_neighbour_downloads` for stock Moonlight, which does not say that it is on Wi-Fi.
    let mut moonlight = wifi("wifi_neighbour_downloads_not_told", 60, air(1));
    moonlight.stream.wireless = false;
    vec![overtaking, longer, lowest, silent, port, moonlight]
}

/// A phone in a 5G cell. Its speed is spread around `median_kbps` as it was in recordings of 4G,
/// for want of 5G ones that show what the network could carry. The cell keeps 2.9 MB for each phone
/// and it is 40 ms to the host and back; both are assumed.
fn mobile(name: &str, median_kbps: u32, achievable_kbps: u32) -> Scenario {
    let mut link = wired(median_kbps);
    (link.cell, link.swings) = (true, Some(MOBILE));
    (link.buffer_ms, link.buffer_kib, link.base_delay_ms) = (60_000, 2_900, 20);
    let mut sc = scenario(name, 60, link);
    (sc.duration_ms, sc.achievable_kbps) = (60_000, achievable_kbps);
    (sc.stream.requested_kbps, sc.stream.away) = (50_000, true);
    sc
}

/// The pauses recorded on `who`'s Wi-Fi, over and over until `until_ms`.
fn pauses(who: &str, until_ms: u64) -> Vec<(u64, u64)> {
    let mut words = include_str!("pauses.txt")
        .lines()
        .find_map(|line| line.strip_prefix(who))
        .unwrap()
        .split_whitespace();
    let whole: u64 = words.next().unwrap().parse().unwrap();
    let once: Vec<(u64, u64)> = words
        .map(|word| word.split_once('-').unwrap())
        .map(|(from, to)| (from.parse().unwrap(), to.parse().unwrap()))
        .collect();
    (0..until_ms.div_ceil(whole))
        .flat_map(|n| once.iter().map(move |p| (p.0 + n * whole, p.1 + n * whole)))
        .collect()
}

/// A stall of `stall_ms` at the end of every `every_ms`, until `until_ms`.
fn every(every_ms: u64, stall_ms: u64, until_ms: u64) -> Vec<(u64, u64)> {
    let ends = (1..=until_ms / every_ms).map(|n| n * every_ms);
    ends.map(|end| (end - stall_ms, end)).collect()
}

/// Links from readings and field notes, each named beside it.
fn recorded() -> Vec<Scenario> {
    vec![
        lan_1g(),
        lan_10g_4k120(),
        lan_random_loss(),
        lan_burst_loss(),
        wifi_good(),
        wifi_airtime_stalls(),
        wifi_good_congestion(),
        wifi_blip(),
        wan_wg_12(),
        // One far faster than the stream, but for a second or more now and then, and one that
        // often is not.
        mobile("mobile_collapses", 100_000, 50_000),
        mobile("mobile_weak", 40_000, 20_000),
        shallow_wall(),
        deep_buffer(),
        cross_traffic_congestion(),
        static_then_motion(),
        still_while_link_slows(),
        half_rate_blip(),
        half_rate_blip_congestion(),
        light_stalls_congestion(),
        wifi_wall(),
        wifi_wall_congestion(),
        raised_wall_congestion(),
    ]
}

/// A wired 1080p60 stream on 1 GbE: the link is never the limit and nothing may move.
pub(super) fn lan_1g() -> Scenario {
    Scenario {
        name: "lan_1g",
        seed: 0x52_4C00,
        duration_ms: 60_000,
        link: LinkCfg {
            capacity: vec![(0, 1_000_000)],
            buffer_ms: 20,
            base_delay_ms: 1,
            ..LinkCfg::default()
        },
        stream: StreamCfg {
            requested_kbps: 80_000,
            port_mbps: 1_000,
            ..StreamCfg::default()
        },
        achievable_kbps: 80_000,
        recover_from_ms: 0,
    }
}

/// 4K120 at 300 Mbps over 10 GbE.
fn lan_10g_4k120() -> Scenario {
    Scenario {
        name: "lan_10g_4k120",
        seed: 0x52_4C01,
        duration_ms: 30_000,
        link: LinkCfg {
            capacity: vec![(0, 10_000_000)],
            buffer_ms: 10,
            base_delay_ms: 1,
            ..LinkCfg::default()
        },
        stream: StreamCfg {
            requested_kbps: 300_000,
            port_mbps: 10_000,
            width: 3840,
            height: 2160,
            fps: 120,
            ..StreamCfg::default()
        },
        achievable_kbps: 300_000,
        recover_from_ms: 0,
    }
}

/// 1 % random loss on a link with room: 20 % FEC repairs it, so the rate must hold.
fn lan_random_loss() -> Scenario {
    let mut sc = lan_1g();
    sc.name = "lan_random_loss";
    sc.seed = 0x52_4C02;
    sc.link.loss_ppm = 10_000;
    sc.stream.port_mbps = 0;
    sc
}

/// Short bursts (about five packets) on 1 GbE: a burst longer than a block's parity loses a
/// frame, which is the recovery path's to answer and not a reason to stay cut.
fn lan_burst_loss() -> Scenario {
    let mut sc = lan_1g();
    sc.name = "lan_burst_loss";
    sc.seed = 0x52_4C03;
    sc.stream.port_mbps = 0;
    sc.link.burst_in_ppm = 150;
    sc.link.burst_out_ppm = 200_000;
    sc.link.burst_loss_ppm = 600_000;
    sc
}

/// One wireless 1080p60 client on good 5 GHz Wi-Fi: 300 Mbps, a 60 ms aggregation queue and a
/// 100 ms airtime stall every 25 s (Punktfunk's C2 calibration).
fn wifi_good() -> Scenario {
    Scenario {
        name: "wifi_good",
        seed: 0x52_5700,
        duration_ms: 70_000,
        link: LinkCfg {
            capacity: vec![(0, 300_000)],
            buffer_ms: 60,
            base_delay_ms: 3,
            stalls: every(25_000, 100, 70_000),
            ..LinkCfg::default()
        },
        stream: StreamCfg {
            requested_kbps: 150_000,
            wireless: true,
            ..StreamCfg::default()
        },
        achievable_kbps: 150_000,
        recover_from_ms: 0,
    }
}

/// A busy channel: a 60 ms airtime stall every five seconds.
fn wifi_airtime_stalls() -> Scenario {
    let mut sc = wifi_good();
    sc.name = "wifi_airtime_stalls";
    sc.seed = 0x52_5701;
    sc.link.capacity = vec![(0, 200_000)];
    sc.link.stalls = every(5_000, 60, sc.duration_ms);
    sc
}

/// [`wifi_good`] with packet-level congestion control and its pacing.
fn wifi_good_congestion() -> Scenario {
    let mut sc = wifi_good();
    sc.name = "wifi_good_congestion";
    sc.seed = 0x52_5702;
    sc.stream.congestion = true;
    sc
}

/// The Wi-Fi blip of the 2026-11-17 review: 80 Mbps, 10 Mbps from 20 s to 40 s, then 80
/// again, under a 40 Mbps stream; judged on how soon it is back at 90 %.
fn wifi_blip() -> Scenario {
    Scenario {
        name: "wifi_blip",
        seed: 0x52_5703,
        duration_ms: 90_000,
        link: LinkCfg {
            capacity: vec![(0, 80_000), (20_000, 10_000), (40_000, 80_000)],
            buffer_ms: 50,
            base_delay_ms: 2,
            ..LinkCfg::default()
        },
        stream: StreamCfg {
            requested_kbps: 40_000,
            wireless: true,
            feedback_ms: 20,
            ..StreamCfg::default()
        },
        achievable_kbps: 40_000,
        recover_from_ms: 40_000,
    }
}

/// A WireGuard tunnel: 12.5 Mbps wandering ±30 % every three minutes behind 450 ms of queue,
/// 0.7 % loss (Punktfunk's C5, from three nights of a reporter's wall at 12.0-12.6 Mbps).
fn wan_wg_12() -> Scenario {
    Scenario {
        name: "wan_wg_12",
        seed: 0x52_5800,
        duration_ms: 180_000,
        link: LinkCfg {
            capacity: vec![(0, 12_500)],
            wander_pct: 30,
            wander_ms: 180_000,
            buffer_ms: 450,
            base_delay_ms: 10,
            loss_ppm: 7_000,
            ..LinkCfg::default()
        },
        stream: StreamCfg {
            requested_kbps: 20_000,
            feedback_ms: 20,
            ..StreamCfg::default()
        },
        achievable_kbps: 7_500,
        recover_from_ms: 0,
    }
}

/// A policer: 50 Mbps with 8 ms of queue under a 75 Mbps stream, so an overshoot shows as
/// loss with the delay flat.
fn shallow_wall() -> Scenario {
    Scenario {
        name: "shallow_wall",
        seed: 0x52_5802,
        duration_ms: 120_000,
        link: LinkCfg {
            capacity: vec![(0, 50_000)],
            buffer_ms: 8,
            base_delay_ms: 2,
            ..LinkCfg::default()
        },
        stream: StreamCfg {
            requested_kbps: 75_000,
            feedback_ms: 20,
            ..StreamCfg::default()
        },
        achievable_kbps: 35_000,
        recover_from_ms: 0,
    }
}

/// The same 50 Mbps wall behind 400 ms of buffer: a standing queue long before any loss
/// (the 2026-11-17 sim's 400 ms at 50 Mbit/s).
fn deep_buffer() -> Scenario {
    let mut sc = shallow_wall();
    sc.name = "deep_buffer";
    sc.seed = 0x52_5803;
    sc.link.buffer_ms = 400;
    sc
}

/// 100 Mbps shared with 40 Mbps of someone else's traffic, congestion control on.
fn cross_traffic_congestion() -> Scenario {
    Scenario {
        name: "cross_traffic_congestion",
        seed: 0x52_5804,
        duration_ms: 90_000,
        link: LinkCfg {
            capacity: vec![(0, 100_000)],
            buffer_ms: 100,
            base_delay_ms: 5,
            cross: Some((0, 40_000)),
            ..LinkCfg::default()
        },
        stream: StreamCfg {
            requested_kbps: 80_000,
            congestion: true,
            feedback_ms: 10,
            ..StreamCfg::default()
        },
        achievable_kbps: 40_000,
        recover_from_ms: 0,
    }
}

/// A desktop left still for 20 s on a 30 Mbps path under a 50 Mbps stream, then a game: loss
/// while the picture is still must not cost the bitrate the game needs.
fn static_then_motion() -> Scenario {
    Scenario {
        name: "static_then_motion",
        seed: 0x52_5805,
        duration_ms: 60_000,
        link: LinkCfg {
            capacity: vec![(0, 30_000)],
            buffer_ms: 50,
            base_delay_ms: 2,
            ..LinkCfg::default()
        },
        stream: StreamCfg {
            requested_kbps: 50_000,
            content: vec![
                ContentPhase {
                    until_ms: 20_000,
                    idle: true,
                    ..ContentPhase::default()
                },
                ContentPhase::default(),
            ],
            feedback_ms: 5,
            ..StreamCfg::default()
        },
        achievable_kbps: 20_000,
        recover_from_ms: 20_000,
    }
}

/// A menu left still while the link drops from 100 to 30 Mbps: nothing is sent that would show it
/// until the game goes on.
fn still_while_link_slows() -> Scenario {
    let still = |until_ms, idle| ContentPhase {
        until_ms,
        idle,
        ..ContentPhase::default()
    };
    let mut link = wired(100_000);
    link.capacity = vec![(0, 100_000), (12_000, 30_000)];
    let mut sc = scenario("still_while_link_slows", 60, link);
    sc.duration_ms = 40_000;
    (sc.achievable_kbps, sc.recover_from_ms) = (18_000, 16_000);
    sc.stream.requested_kbps = 50_000;
    sc.stream.content = vec![
        still(8_000, false),
        still(16_000, true),
        still(u64::MAX, false),
    ];
    sc
}

/// A game at 60 fps on a 120 fps stream over Wi-Fi that drops from 80 to 10 Mbps for 20 s: it
/// sends less than the bitrate it is allowed, and still has to get all of it back.
fn half_rate_blip() -> Scenario {
    Scenario {
        name: "half_rate_blip",
        seed: 0x52_4C0E,
        duration_ms: 120_000,
        link: LinkCfg {
            capacity: vec![(0, 80_000), (20_000, 10_000), (40_000, 80_000)],
            buffer_ms: 50,
            base_delay_ms: 2,
            ..LinkCfg::default()
        },
        stream: StreamCfg {
            requested_kbps: 40_000,
            fps: 120,
            content: vec![ContentPhase {
                every: 2,
                ..ContentPhase::default()
            }],
            wireless: true,
            ..StreamCfg::default()
        },
        achievable_kbps: 40_000,
        recover_from_ms: 40_000,
    }
}

/// The same with `bitrate_adaptation = delay`.
fn half_rate_blip_congestion() -> Scenario {
    let mut sc = half_rate_blip();
    sc.name = "half_rate_blip_congestion";
    sc.stream.congestion = true;
    sc.stream.feedback_ms = 5;
    sc
}

/// A calm scene that needs 3 of its 40 Mbps, `bitrate_adaptation = delay`, on fast Wi-Fi that
/// stops for 100 ms every 25 s: frames are lost, and a lower rate would not have saved them.
fn light_stalls_congestion() -> Scenario {
    Scenario {
        name: "light_stalls_congestion",
        seed: 0x52_4C0F,
        duration_ms: 120_000,
        link: LinkCfg {
            capacity: vec![(0, 300_000)],
            buffer_ms: 60,
            base_delay_ms: 3,
            stalls: every(25_000, 100, 120_000),
            ..LinkCfg::default()
        },
        stream: StreamCfg {
            requested_kbps: 40_000,
            wireless: true,
            congestion: true,
            feedback_ms: 5,
            content: vec![ContentPhase {
                need_kbps: 3_000,
                ..ContentPhase::default()
            }],
            ..StreamCfg::default()
        },
        achievable_kbps: 40_000,
        recover_from_ms: 0,
    }
}

/// 40 Mbps over Wi-Fi that carries 30, behind a 200 ms buffer.
fn wifi_wall() -> Scenario {
    Scenario {
        name: "wifi_wall",
        seed: 0x52_4C10,
        duration_ms: 120_000,
        link: LinkCfg {
            capacity: vec![(0, 30_000)],
            buffer_ms: 200,
            base_delay_ms: 3,
            ..LinkCfg::default()
        },
        stream: StreamCfg {
            requested_kbps: 40_000,
            wireless: true,
            ..StreamCfg::default()
        },
        achievable_kbps: 24_000,
        recover_from_ms: 0,
    }
}

/// The same with `bitrate_adaptation = delay`.
fn wifi_wall_congestion() -> Scenario {
    let mut sc = wifi_wall();
    sc.name = "wifi_wall_congestion";
    sc.stream.congestion = true;
    sc.stream.feedback_ms = 5;
    sc
}

/// The same narrow link under a 60 fps game on a 120 fps stream, whose pictures the host gives
/// more than a stream frame's bits.
fn raised_wall_congestion() -> Scenario {
    let mut sc = wifi_wall_congestion();
    sc.name = "raised_wall_congestion";
    sc.stream.fps = 120;
    sc.stream.content[0].every = 2;
    sc
}
