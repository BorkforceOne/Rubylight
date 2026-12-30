//! The checked-in baseline: what today's controllers do on every scenario, and the behaviour
//! every target checks whatever its floating-point library.
//!
//! Adapted from Punktfunk's `abr/sim/baseline.rs` (<https://github.com/punktfunk/punktfunk>,
//! Copyright (c) 2026 unom - Enrico Bühler, used under the MIT license); modified for Rubylight
//! in 2026. The simulator is integer-only and seeded, so the comparison is equality, not a
//! tolerance. A change that moves a cell re-blesses `baseline.tsv` in the same diff
//! (`ABR_SIM_BLESS=1`) and the reviewer reads which rows moved and why.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::{HEADER, run, scenarios};

const BASELINE: &str = include_str!("baseline.tsv");

fn table() -> String {
    let mut out = String::from(HEADER);
    let rows = scenarios::all();
    let next = AtomicUsize::new(0);
    let work = || {
        std::iter::from_fn(|| {
            let n = next.fetch_add(1, Ordering::Relaxed);
            rows.get(n).map(|sc| (n, run(sc).row(sc.name)))
        })
        .collect::<Vec<_>>()
    };
    let mut done = std::thread::scope(|scope| {
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let threads: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        let done = threads
            .into_iter()
            .flat_map(|thread| thread.join().unwrap());
        done.collect::<Vec<_>>()
    });
    done.sort_unstable();
    for (_, row) in done {
        out.push('\n');
        out.push_str(&row);
    }
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by_name(name: &str) -> super::super::Metrics {
        let sc = scenarios::all()
            .into_iter()
            .find(|sc| sc.name == name)
            .expect("a scenario of that name");
        run(&sc)
    }

    /// Every cell, compared for equality. `ABR_SIM_BLESS=1` rewrites the file.
    #[test]
    #[cfg_attr(
        not(all(target_os = "windows", target_arch = "x86_64")),
        ignore = "compared on x86_64 Windows; another libm may move a controller's powf/exp by a bit"
    )]
    fn the_baseline_is_what_todays_controllers_do() {
        let got = table();
        if std::env::var("ABR_SIM_BLESS").is_ok_and(|v| v != "0") {
            let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/abr_sim/baseline.tsv");
            std::fs::write(path, &got).expect("rewrite the baseline");
            return;
        }
        assert!(
            BASELINE.lines().eq(got.lines()),
            "the controllers do something else now, saved > new:\n{}\nIf every one of these is \
             meant, save them and say why in the commit:\nABR_SIM_BLESS=1 python tools/dev.py cargo \
             -- test -p butterpollo-media-policy --locked --lib abr_sim -- --include-ignored\n\
             The table is now\n{got}",
            moved(&got)
        );
    }

    fn cells(row: &str) -> impl Iterator<Item = &str> {
        row.split('\t')
    }

    /// The rows that are not as they were saved, with the cells that differ.
    fn moved(new: &str) -> String {
        let row = |table: &'static str, name| table.lines().find(|r| cells(r).next() == name);
        let gone = BASELINE.lines().map(|old| cells(old).next().unwrap());
        let gone = gone.filter(|name| !new.lines().any(|row| cells(row).next() == Some(name)));
        let gone = gone.map(|name| format!("{name}: gone\n"));
        let moved = new
            .lines()
            .filter(|new| !BASELINE.lines().any(|old| old == *new));
        let moved = moved.map(|new| {
            let name = cells(new).next();
            let old = row(BASELINE, name).unwrap_or_default();
            let differs = cells(HEADER).zip(cells(old).zip(cells(new)));
            let differs = differs.filter(|(_, (a, b))| a != b);
            let differs: Vec<_> = differs
                .map(|(head, (a, b))| format!("{head} {a} > {b}"))
                .collect();
            format!("{}: {}\n", name.unwrap(), differs.join(", "))
        });
        moved.chain(gone).collect()
    }

    /// What no saved table may say, however it came about. A stream that its link carries with
    /// ease keeps its bitrate; any other gets two fifths of what the link holds, and its bitrate
    /// back once the link recovers. No link costs more than one picture in ten, or makes two in
    /// three late.
    #[test]
    fn no_saved_scenario_does_harm() {
        const EASE: [&str; 13] = [
            "lan_1g",
            "lan_10g_4k120",
            "lan_random_loss",
            "lan_burst_loss",
            "wifi_neighbour_downloads_60fps",
            "wifi_neighbour_downloads_480fps",
            "wifi_neighbour_downloads_not_told_60fps",
            "wifi_laptop_pauses_60fps",
            "wifi_laptop_pauses_480fps",
            "device_256kib_buffer_60fps",
            "device_256kib_buffer_480fps",
            "wifi_packets_overtake_60fps",
            "way_becomes_18ms_longer_60fps",
        ];
        // Refused today. A controller that does better takes its scenarios off.
        const KNOWN: [&str; 6] = [
            // The downloads keep the router's queue full, and nothing gives way to them. The Wi-Fi
            // swings so much that the stream gets under two fifths of what its median would hold.
            "shared_100mbps_download_60fps",
            "wifi_restaurant_swings_60fps",
            "shared_100mbps_download_480fps",
            "wifi_restaurant_swings_480fps",
            // The host does not know what this encoder writes at least, and raises the repair
            // share until both together are more than the link holds.
            "encoder_lowest_14mbps_on_20mbps_60fps",
            // The client tells of a 100 Mbps port and its user wants more. The host paces to the
            // port, so nothing gets lost on the way; it skips every ninth picture instead, and
            // `LinkRate` never hears of that.
            "limited_100mbps_port_told_60fps",
        ];
        let column = |name| cells(HEADER).position(|head| head == name).unwrap();
        let (mean, back) = (column("mean_kbps"), column("to90_s"));
        let (lost, late) = (column("lost_10min"), column("late_permille"));
        let rows: Vec<Vec<&str>> = BASELINE
            .lines()
            .skip(1)
            .map(|r| cells(r).collect())
            .collect();
        let scenarios = scenarios::all();
        assert!(
            rows.iter()
                .map(|row| row[0])
                .eq(scenarios.iter().map(|sc| sc.name))
        );
        for name in EASE.iter().chain(&scenarios::NOISY) {
            assert!(rows.iter().any(|row| row[0] == *name), "{name}");
        }
        let harmed = rows.iter().zip(&scenarios).filter(|(row, sc)| {
            let cell = |i: usize| row[i].parse::<u32>().unwrap();
            let least = if EASE.contains(&sc.name) {
                sc.stream.requested_kbps
            } else {
                sc.achievable_kbps * 2 / 5
            };
            cell(mean) < least
                || cell(back) == 99_999
                || cell(lost) > sc.stream.fps * 60
                || cell(late) > 667
        });
        let harmed: Vec<_> = harmed.map(|(_, sc)| sc.name).collect();
        assert_eq!(harmed, KNOWN);
    }

    #[test]
    fn a_run_is_reproducible() {
        let sc = scenarios::lan_1g();
        assert_eq!(run(&sc), run(&sc));
    }

    #[test]
    fn every_scenario_name_is_unique() {
        let mut names: Vec<_> = scenarios::all().iter().map(|sc| sc.name).collect();
        names.sort_unstable();
        let count = names.len();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    /// A link that carries the stream sees exactly the path it took without any controller.
    #[test]
    fn a_clean_wired_link_is_never_touched() {
        let m = by_name("lan_1g");
        assert_eq!((m.cuts, m.lost_10min, m.mean_kbps), (0, 0, 80_000));
        assert_eq!(m.decisions, 0x811c_9dc5, "no decision at all");
    }

    /// Loss FEC repairs is not the rate's doing.
    #[test]
    fn loss_that_fec_repairs_keeps_the_rate() {
        let m = by_name("lan_random_loss");
        assert_eq!(m.cuts, 0);
        assert_eq!(m.mean_kbps, 80_000);
    }

    /// A link that drops under the stream is cut, and the rate comes back once it recovers.
    #[test]
    fn a_blip_is_cut_and_climbed_out_of() {
        let m = by_name("wifi_blip");
        assert!(m.cuts >= 1, "{m:?}");
        assert!(m.to90_s < 99_999, "never back at 90 %: {m:?}");
    }

    /// A stream over its path is held near the path and does not keep the queue full.
    #[test]
    fn a_wall_is_found_and_respected() {
        // Behind the 8 ms of queue `LinkRate` stays at the link's speed, in half of the seconds a
        // little above it: repair packets make up for what is lost there.
        for (name, over_link_pct, queue_ms) in [("shallow_wall", 67, 5), ("deep_buffer", 50, 300)] {
            let m = by_name(name);
            assert!(m.cuts >= 1, "{name}: {m:?}");
            assert!(m.mean_kbps < 75_000, "{name}: {m:?}");
            assert!(m.over_link_pct < over_link_pct, "{name}: {m:?}");
            assert!(m.queue_p95_ms <= queue_ms, "{name}: {m:?}");
        }
    }

    #[test]
    fn wifi_clients_with_and_without_progress_pings_drain_a_deep_queue() {
        let mut sc = scenarios::all()
            .into_iter()
            .find(|sc| sc.name == "deep_buffer")
            .unwrap();
        sc.stream.wireless = true;
        for progress in [false, true] {
            sc.stream.progress_pings = progress;
            let m = run(&sc);
            assert!(m.cuts >= 1, "progress={progress}: {m:?}");
            assert!(m.over_link_pct < 50, "progress={progress}: {m:?}");
            assert!(
                m.queue_p95_ms < sc.link.buffer_ms,
                "progress={progress}: {m:?}"
            );
        }
    }

    /// A game slower than the stream gets its whole bitrate back, under both controllers.
    #[test]
    fn a_game_at_half_the_stream_rate_gets_its_bitrate_back() {
        for name in ["half_rate_blip", "half_rate_blip_congestion"] {
            let m = by_name(name);
            assert!(m.cuts >= 1, "{name}: {m:?}");
            assert!(m.to90_s <= 45, "{name}: {m:?}");
        }
    }

    /// Wi-Fi that stops for a moment and drains at once is no congestion, with a full picture
    /// or a calm one.
    #[test]
    fn short_wifi_stalls_do_not_cut_under_congestion_control() {
        let m = by_name("light_stalls_congestion");
        assert_eq!((m.cuts, m.mean_kbps), (0, 40_000), "{m:?}");
        // Here a stall loses packets, which raises the repair share, and the video gives a little
        // for that.
        let m = by_name("wifi_good_congestion");
        assert_eq!(m.cuts, 0, "{m:?}");
        assert!(m.mean_kbps >= 148_500, "{m:?}");
    }

    /// What congestion control is for: on a link that carries less than the stream it keeps
    /// the queue far shorter than link-rate control does, and loses fewer frames, for at most
    /// 15 % of the bitrate.
    #[test]
    fn congestion_control_keeps_the_queue_short_on_a_narrow_link() {
        let (on, delay) = (by_name("wifi_wall"), by_name("wifi_wall_congestion"));
        assert!(delay.queue_p95_ms * 2 < on.queue_p95_ms, "{on:?} {delay:?}");
        assert!(delay.lost_10min < on.lost_10min, "{on:?} {delay:?}");
        assert!(delay.mean_kbps * 20 > on.mean_kbps * 17, "{on:?} {delay:?}");
        // A game at half the stream's rate whose pictures get more each is no exception.
        let raised = by_name("raised_wall_congestion");
        assert!(raised.cuts >= 1, "{raised:?}");
        assert!(
            raised.queue_p95_ms * 2 < on.queue_p95_ms * 3,
            "{on:?} {raised:?}"
        );
    }
}
