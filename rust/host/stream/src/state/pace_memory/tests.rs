//! Tests for the Wi-Fi pace a device's next stream starts from.
use super::*;
use crate::state::test_support::Fixture;
use butterpollo_media_policy::rtsp::Negotiated;
use butterpollo_session::session::Role;
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

const NOW: u64 = 1_800_000_000;
const BASE: u64 = 800_000_000;
const DEMAND: u64 = 65_000_000;
/// Twice the 50 Mbps these streams run at, one step more, and four times that.
const START: u64 = 100_000_000;
const ORDINARY: u64 = 112_500_000;
const CEILING: u64 = 200_000_000;

fn wifi(f: &Fixture, client: &Client, address: &str, wireless: bool) -> Arc<Session> {
    let mut launch = f.launch(client.clone(), Role::Stream);
    launch.peer = address.parse().unwrap();
    let s = Session::new(
        launch,
        Negotiated {
            codec: 1,
            bitrate_kbps: 50_000,
            client_wireless: wireless,
            moonlight_features: butterpollo_media_policy::rtsp::FEC_STATUS_FEATURE,
            ..Default::default()
        },
    );
    s.configure_automatic_pacing(wireless);
    s
}

/// A second paired device.
fn another(f: &Fixture) -> Client {
    let client = Client {
        uuid: "another-device".into(),
        cert: butterpollo_crypto::crypto::Identity::generate()
            .unwrap()
            .certificate,
        ..f.client(0x071f1f00)
    };
    let mut paired = f.host.paired.write().unwrap();
    paired.add(&f.host.paired_path, client.clone()).unwrap();
    drop(paired);
    client
}

/// Busy pictures without a loss, looked at every `every` ms: the pace after them.
fn play(s: &Session, start: Instant, ms: std::ops::RangeInclusive<u64>, every: usize) -> u64 {
    let mut pace = s.video_pacing_bps(BASE, DEMAND);
    for at in ms.step_by(every) {
        let now = start + Duration::from_millis(at);
        let frames = 60 * at / 1000;
        s.stats.frames.store(frames, Ordering::Relaxed);
        s.stats.packets.store(frames * 92, Ordering::Relaxed);
        s.stats.bytes.store(frames * 105_000, Ordering::Relaxed);
        s.stats.video_frame.store(frames + 1, Ordering::Release);
        s.record_control_ping(now, &[4, 0, 0, 0, 0, 0, 0, 0]);
        s.tick_automatic_pacing_step(now, Duration::from_millis(3));
        pace = s.video_pacing_bps(BASE, DEMAND);
    }
    pace
}

/// The pace after the first second, which is [`ORDINARY`] for a stream that remembers nothing.
fn first_second(s: &Session, start: Instant) -> u64 {
    assert_eq!(s.video_pacing_bps(BASE, DEMAND), START);
    play(s, start, 0..=960, 120)
}

/// One stream of `seconds`: the pace after its first second.
fn stream(f: &Fixture, client: &Client, address: &str, now: u64, seconds: u64) -> u64 {
    let s = wifi(f, client, address, true);
    let mut guard = f.host.remember_wifi_pace_on(&s, 7, now);
    let start = Instant::now();
    let pace = first_second(&s, start);
    play(&s, start, 1_460..=seconds * 1_000, 500);
    let token = guard.token.take().unwrap();
    f.host
        .save_wifi_pace(token, s.carried_pace().unwrap(), || now)
        .unwrap();
    pace
}

#[test]
fn the_next_stream_on_the_same_network_reaches_the_last_ones_pace_within_a_second() {
    let f = Fixture::new();
    let c = f.client(0x071f1f00);
    assert_eq!(stream(&f, &c, "192.168.7.20", NOW, 30), ORDINARY);
    // Another address of the same network, and the device's second screen.
    assert_eq!(stream(&f, &c, "192.168.7.31", NOW + 60, 1), CEILING);
    let screen = c.clone().second_screen();
    assert_eq!(stream(&f, &screen, "192.168.7.20", NOW + 60, 1), CEILING);
    // The console lists it, so that it can be reset.
    let listed = f.host.wifi_pace_links_at(NOW + 60);
    assert_eq!(listed.keys().collect::<Vec<_>>(), [&c.uuid]);
    assert_eq!(
        listed[&c.uuid],
        [json!({
            "network": "192.168.7.0/24",
            "kbps": CEILING / 1000,
            "expires_in_seconds": RETENTION - 60,
        })]
    );
    // It survives a restart of the host.
    let reopened = Host::load(f.host.directory.clone(), f.host.assets.clone(), None).unwrap();
    let s = wifi(&f, &c, "192.168.7.20", true);
    let guard = reopened.remember_wifi_pace_on(&s, 7, NOW + 120);
    assert_eq!(first_second(&s, Instant::now()), CEILING);
    drop(guard);
}

#[test]
fn another_network_device_interface_or_week_starts_as_always() {
    let f = Fixture::new();
    let c = f.client(0x071f1f00);
    let other = another(&f);
    stream(&f, &c, "192.168.7.20", NOW, 30);
    assert_eq!(stream(&f, &c, "192.168.8.20", NOW + 1, 1), ORDINARY);
    assert_eq!(stream(&f, &other, "192.168.7.20", NOW + 1, 1), ORDINARY);
    for (interface, now, pace) in [
        (8, NOW + 1, ORDINARY),
        (7, NOW + RETENTION - 1, CEILING),
        (7, NOW + RETENTION, ORDINARY),
        (7, NOW - 1, ORDINARY),
    ] {
        let s = wifi(&f, &c, "192.168.7.20", true);
        let mut guard = f.host.remember_wifi_pace_on(&s, interface, now);
        guard.token = None;
        assert_eq!(first_second(&s, Instant::now()), pace, "{interface} {now}");
    }
    // A wired stream neither uses nor writes it.
    let wired = wifi(&f, &c, "192.168.7.20", false);
    assert!(
        f.host
            .remember_wifi_pace_on(&wired, 7, NOW + 1)
            .token
            .is_none()
    );
    // Nor one whose client does not say what it lost.
    let mut launch = f.launch(c.clone(), Role::Stream);
    launch.peer = "192.168.7.20".parse().unwrap();
    let silent = Session::new(
        launch,
        Negotiated {
            codec: 1,
            bitrate_kbps: 50_000,
            client_wireless: true,
            ..Default::default()
        },
    );
    silent.configure_automatic_pacing(true);
    assert!(
        f.host
            .remember_wifi_pace_on(&silent, 7, NOW + 1)
            .token
            .is_none()
    );
}

#[test]
fn a_short_or_roamed_stream_changes_nothing_and_a_reset_or_unpairing_forgets() {
    let f = Fixture::new();
    let c = f.client(0x071f1f00);
    stream(&f, &c, "192.168.7.20", NOW, 5);
    assert_eq!(stream(&f, &c, "192.168.7.20", NOW, 1), ORDINARY);
    let roamed = wifi(&f, &c, "192.168.7.20", true);
    let guard = f.host.remember_wifi_pace_on(&roamed, 7, NOW);
    play(&roamed, Instant::now(), 0..=30_000, 500);
    roamed.roamed("192.168.9.20".parse().unwrap(), Instant::now());
    drop(guard);
    assert!(read(&f.host.paired.read().unwrap(), loss_memory::unix_now()).is_empty());

    stream(&f, &c, "192.168.7.20", NOW, 30);
    // A stream that began before the reset does not bring the pace back.
    let old = wifi(&f, &c, "192.168.7.20", true);
    let mut guard = f.host.remember_wifi_pace_on(&old, 7, NOW + 1);
    play(&old, Instant::now(), 0..=30_000, 500);
    f.host.reset_keyframe_loss(&c.uuid).unwrap();
    let token = guard.token.take().unwrap();
    f.host
        .save_wifi_pace(token, old.carried_pace().unwrap(), || NOW + 1)
        .unwrap();
    assert_eq!(stream(&f, &c, "192.168.7.20", NOW + 2, 30), ORDINARY);
    f.host.unpair_with_network_history(Some(&c.uuid)).unwrap();
    let state = f.host.paired.read().unwrap();
    assert_eq!(state.document["root"][FIELD], json!([]));
}

#[test]
fn a_streams_end_changes_the_memory_only_with_evidence() {
    let saved = Link {
        client_id: "a".into(),
        network: "n".into(),
        interface: 1,
        bps: CEILING,
        observed_at: NOW,
    };
    let pace = |bps, at_ceiling, start_failed| CarriedPace {
        bps,
        at_ceiling,
        start_failed,
    };
    for (pace, later, expected) in [
        // Nothing proven.
        (pace(None, false, false), 0, Change::Keep),
        (pace(None, false, true), 0, Change::Forget),
        // A smaller stream, or the same pace again: refreshed once a day.
        (pace(Some(40_000_000), true, false), 0, Change::Keep),
        (pace(Some(CEILING), true, false), 60, Change::Keep),
        (
            pace(Some(CEILING), true, false),
            REFRESH,
            Change::Save(CEILING),
        ),
        (
            pace(Some(300_000_000), true, false),
            0,
            Change::Save(300_000_000),
        ),
        // The link carried less than before.
        (
            pace(Some(120_000_000), false, false),
            0,
            Change::Save(120_000_000),
        ),
        (
            pace(Some(40_000_000), true, true),
            0,
            Change::Save(40_000_000),
        ),
    ] {
        assert_eq!(
            change(Some(&saved), pace, NOW + later),
            expected,
            "{pace:?}"
        );
    }
    assert_eq!(change(None, pace(None, false, true), NOW), Change::Keep);
    assert_eq!(
        change(None, pace(Some(5), false, false), NOW),
        Change::Save(5)
    );
}

#[test]
fn addresses_name_the_network_the_packets_cross() {
    for (address, network) in [
        ("192.168.1.77", Some("192.168.1.0/24")),
        ("::ffff:10.1.2.3", Some("10.1.2.0/24")),
        ("198.51.100.25", Some("198.51.100.25")),
        ("2001:db8:1:2:3:4:5:6", Some("2001:db8:1:2::/64")),
        ("127.0.0.1", None),
        ("127.78.1.2", None),
        ("::1", None),
        ("0.0.0.0", None),
    ] {
        assert_eq!(
            network_of(address.parse().unwrap()).as_deref(),
            network,
            "{address}"
        );
    }
}
