//! Limits a stream's game to the exact refresh rate of the device's display.
//!
//! `butterpollo_media_policy::client_refresh` measures the rate while the device streams. It is
//! kept with the paired device, so that its next stream starts with it: with the limit, and with a
//! virtual display that refreshes at a multiple of it.
//!
//! Only Linux also moves the limit of the game that runs, to a new measurement and, bit by bit, to
//! the device's latch ([`steer`]): there that is one write to memory the game shares. RTSS holds a
//! rate like 119.73 fps just as exactly, but reloads its profile in the game for each new one: the
//! game stood still for 140 to 240 ms (RTSS 7.3.5), more than the exact rate would win back.
use crate::state::{Session, Shared};
use butterpollo_config::config::Config;
use butterpollo_media_policy::{
    client_refresh::{exact_rate, kept_refresh},
    framegen::Rate,
    rtsp::Negotiated,
};
use butterpollo_session::state::Client;
use std::{sync::atomic::Ordering, time::Instant};

/// The measured refresh in millihertz, in the paired device's entry.
const MEASURED: &str = "measured_refresh_mhz";
/// A smaller difference from the rate in use is the measurement's own.
const CHANGE_MHZ: u32 = 20;

fn measured(client: &Client) -> Option<Rate> {
    kept_refresh(client.extra.get(MEASURED)?.as_u64()?)
}

/// The rate to limit a game to and to derive the virtual display's refresh from: the stream's,
/// made exact for the device's display once that was measured.
pub fn game_rate(client: &Client, stream: &Negotiated) -> Rate {
    exact(measured(client), stream)
}
fn exact(refresh: Option<Rate>, stream: &Negotiated) -> Rate {
    let nominal = Rate(stream.fps_millihz());
    refresh.map_or(nominal, |refresh| exact_rate(nominal, refresh))
}

/// What was measured in this stream, else in an earlier one.
fn known(s: &Session) -> Option<Rate> {
    match s.measured_refresh_mhz.load(Ordering::Relaxed) {
        0 => measured(&s.launch.client),
        mhz => Some(Rate(mhz)),
    }
}

/// Stops the measurement once the client's reports have run out. The phase lock says when: a still
/// picture, for which no client reports, does not count.
fn pause_without_reports(s: &Session, now: Instant) {
    if !s.client_refresh.reporting() {
        return;
    }
    // Under its lock, so that a report that arrives now is not taken for one before the pause.
    let mut sync = s.phase_sync.lock().unwrap();
    if !sync.reporting(now) {
        s.client_refresh.idle();
    }
}

/// Takes a finished measurement: keeps it with the device and, on Linux, moves the running limit
/// to it.
pub(super) fn follow(h: &Shared, s: &Session, config: &Config, stream: &Negotiated) {
    pause_without_reports(s, Instant::now());
    let Some(refresh) = s.client_refresh.take() else {
        return;
    };
    let last = known(s);
    if remember(h, s, refresh, stream) && cfg!(target_os = "linux") {
        move_limit(s, config, exact(last, stream), exact(Some(refresh), stream));
    }
}

/// Keeps a measurement for this stream, and with the device for the next one. Not one that only
/// differs from what is known by the measurement's own error.
fn remember(h: &Shared, s: &Session, refresh: Rate, stream: &Negotiated) -> bool {
    if known(s).is_some_and(|last| last.0.abs_diff(refresh.0) < CHANGE_MHZ) {
        return false;
    }
    s.measured_refresh_mhz.store(refresh.0, Ordering::Relaxed);
    tracing::info!(
        client = %s.launch.client.name,
        refresh_mhz = refresh.0,
        stream_mhz = stream.fps_millihz(),
        game_mhz = exact(Some(refresh), stream).0,
        "measured the device's display refresh rate"
    );
    save(h, s.launch.client.uuid.clone(), refresh);
    true
}

/// Saves the rate with the device. The stream waits neither for the disk nor for whoever holds the
/// devices.
fn save(h: &Shared, uuid: String, refresh: Rate) {
    let host = h.clone();
    let spawned = std::thread::Builder::new()
        .name("keep-refresh".into())
        .spawn(move || {
            let mut paired = host.paired.write().unwrap();
            let Some(client) = paired.clients.iter_mut().find(|client| client.uuid == uuid) else {
                return;
            };
            client.extra.insert(MEASURED.into(), refresh.0.into());
            if let Err(error) = paired.save(&host.paired_path) {
                tracing::warn!(error = %format!("{error:#}"), "the device's measured refresh rate could not be saved");
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "the device's measured refresh rate could not be saved: no thread");
    }
}

fn move_limit(s: &Session, config: &Config, before: Rate, rate: Rate) {
    let policy = {
        let mut policy = s.launch.limiter_policy.lock().unwrap();
        // A limit the user chose, or an app's own, is not the stream's rate and stays.
        let Some(policy) = policy.as_mut().filter(|policy| policy.rate == before) else {
            return;
        };
        policy.rate = rate;
        policy.clone()
    };
    butterpollo_win_io::limiter::retarget_rate(config, &policy, || {});
}

/// Moves the running limit a little, so that the game's pictures are ready just before the
/// device's latch. Only from a measured rate: at the nominal one they pass the latch anyway.
#[cfg(target_os = "linux")]
pub(super) fn steer(s: &Session, stream: &Negotiated) {
    let now = Instant::now();
    // Ten times a second; nothing else is looked up between.
    if !s.limit_phase.lock().unwrap().due(now) {
        return;
    }
    let Some(refresh) = known(s) else { return };
    let rate = exact(Some(refresh), stream);
    let limited = s
        .launch
        .limiter_policy
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|policy| policy.enabled && policy.rate == rate);
    if !limited {
        return;
    }
    let steered = s.limit_phase.lock().unwrap().take(rate, now);
    if let Some(steered) = steered {
        butterpollo_win_io::limiter::steer(steered);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(fps: u32) -> Negotiated {
        Negotiated {
            fps,
            ..Default::default()
        }
    }

    #[test]
    fn a_measured_device_gets_its_exact_rate_for_the_game_and_the_virtual_display() {
        let f = crate::state::test_support::Fixture::new();
        let mut client = f.client(0);
        assert_eq!(game_rate(&client, &stream(120)), Rate(120_000));
        client.extra.insert(MEASURED.into(), 119_730.into());
        assert_eq!(game_rate(&client, &stream(120)), Rate(119_730));
        assert_eq!(game_rate(&client, &stream(60)), Rate(59_865));
        assert_eq!(game_rate(&client, &stream(144)), Rate(144_000));
        for damaged in [1_197_300, u64::from(u32::MAX), u64::MAX] {
            let mut client = client.clone();
            client.extra.insert(MEASURED.into(), damaged.into());
            assert_eq!(game_rate(&client, &stream(120)), Rate(120_000), "{damaged}");
        }

        let launch = f.launch(client, butterpollo_session::session::Role::Stream);
        let policy = |config: &str, virtual_mode| {
            let config = Config::parse(config).unwrap();
            let policy = crate::display_session::frame_policy(
                None,
                &launch,
                &stream(120),
                &config,
                virtual_mode,
            );
            policy.unwrap().0
        };
        let twice = policy("virtual_display_refresh=legacy", true);
        assert_eq!(
            (twice.rate, twice.display_rate),
            (Rate(119_730), Rate(239_460))
        );
        assert_eq!(twice.nominal, Rate(120_000));
        let chosen = policy("frame_limiter_fps_limit=116", true);
        assert_eq!(
            (chosen.rate, chosen.nominal),
            (Rate(116_000), Rate(116_000))
        );
        // Chosen by hand, though the display was measured at the same rate.
        let chosen = policy("frame_limiter_fps_limit=119.73", true);
        assert_eq!(
            (chosen.rate, chosen.nominal),
            (Rate(119_730), Rate(119_730))
        );
        let same = policy("virtual_display_refresh=disabled", true);
        assert_eq!(same.display_rate, Rate(119_730));
        // A monitor has no such mode; its game can still be limited to the rate.
        let monitor = policy("frame_limiter_enable=always", false);
        assert_eq!(
            (monitor.rate, monitor.display_rate),
            (Rate(119_730), Rate(120_000))
        );
    }

    #[test]
    fn reports_that_run_out_stop_the_measurement() {
        use butterpollo_media_policy::phase_sync::PhaseSync;
        let f = crate::state::test_support::Fixture::new();
        let launch = f.launch(f.client(0), butterpollo_session::session::Role::Stream);
        let s = Session::new(launch, stream(120));
        let report = rubylight_protocol::phase_lock::Report {
            frames: 60,
            period_ns: 8_333_333,
            lead_ns: 1_000_000,
            spread_ns: 500_000,
        };
        let start = Instant::now();
        let mut sync = s.phase_sync.lock().unwrap();
        sync.on_payload(start, &report.encode()).unwrap();
        // A still picture, sent again: no client reports for it.
        let still = start + PhaseSync::TIMEOUT / 2;
        sync.resent(still);
        drop(sync);
        s.client_refresh.report(&report);

        pause_without_reports(&s, start + PhaseSync::TIMEOUT);
        assert!(s.client_refresh.reporting());
        pause_without_reports(&s, still + PhaseSync::TIMEOUT);
        assert!(!s.client_refresh.reporting());
    }

    #[test]
    fn a_measurement_is_kept_with_the_device() {
        let f = crate::state::test_support::Fixture::new();
        let launch = f.launch(f.client(0), butterpollo_session::session::Role::Stream);
        let s = Session::new(launch, stream(120));
        assert_eq!(known(&s), None);
        assert!(remember(&f.host, &s, Rate(119_730), &stream(120)));
        assert_eq!(known(&s), Some(Rate(119_730)));
        let kept = || {
            let paired = f.host.paired.read().unwrap();
            measured(&paired.clients[0])
        };
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while kept().is_none() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(kept(), Some(Rate(119_730)));
        // The same display measured again, a little off.
        assert!(!remember(&f.host, &s, Rate(119_740), &stream(120)));
        assert_eq!(known(&s), Some(Rate(119_730)));
    }
}
