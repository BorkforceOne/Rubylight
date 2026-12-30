//! Unit tests for roaming pacing, FEC restoration, and control socket restart backoff.

use super::super::*;
use crate::state::test_support::Fixture;

#[test]
fn restart_on_new_path_reconfigures_pacing_for_lan_and_wan_roaming() {
    let f = Fixture::new();
    let config = Config::default();
    let client = f.client(u32::MAX);
    let s = f.session(client, Role::Stream);

    // Start on LAN (wired stock client): automatic pacing off, keyframe-loss pacing on.
    s.roamed("192.168.1.50".parse().unwrap(), Instant::now());
    restart_on_new_path(&s, &config);
    assert!(!s.automatic_pacing_enabled());
    assert!(s.keyframe_loss.lock().unwrap().enabled());

    // Roam to WAN (unknown link): automatic pacing on, keyframe-loss pacing off.
    s.roamed("203.0.113.10".parse().unwrap(), Instant::now());
    restart_on_new_path(&s, &config);
    assert!(s.automatic_pacing_enabled());
    assert!(!s.keyframe_loss.lock().unwrap().enabled());

    // Roam back to LAN: automatic pacing turns back off and keyframe-loss pacing restores.
    s.roamed("192.168.1.50".parse().unwrap(), Instant::now());
    restart_on_new_path(&s, &config);
    assert!(!s.automatic_pacing_enabled());
    assert!(s.keyframe_loss.lock().unwrap().enabled());
}

#[test]
fn restart_on_new_path_restores_the_configured_fec_share_after_roam() {
    let f = Fixture::new();
    let client = f.client(u32::MAX);
    let wired_session = |link_mbps| {
        let mut launch = f.launch(client.clone(), Role::Stream);
        launch.peer = "192.168.1.50".parse().unwrap();
        Session::new(
            launch,
            butterpollo_media_policy::rtsp::Negotiated {
                codec: 1,
                pyrowave_client_link_mbps: link_mbps,
                ..Default::default()
            },
        )
    };

    // A measured wired client with no explicit `fec_percentage` starts
    // at the wired-LAN default: 10 % ordinary frames, 20 % recovery
    // floor (the configured default share).
    let config = Config::default();
    let s = wired_session(1000);
    configure_video_fec_on_route(&s, &config, |_| false).unwrap();
    assert_eq!(s.fec_percent(), 20);
    let s = wired_session(1000);
    configure_video_fec_on_route(&s, &config, |_| true).unwrap();
    assert_eq!(s.client_link_mbps(), 1000);
    assert_eq!(s.fec_percent(), 10);
    assert_eq!(s.fec_ceiling(), 20);
    assert_eq!(s.frame_fec_percent(false), 10);
    assert_eq!(s.frame_fec_percent(true), 20);

    // Roaming invalidates the hint (`client_link_mbps` is 0 after a
    // roam): the lowered share must lapse back to the configured one on
    // the new path, not ride along until the next stream.
    s.roamed("203.0.113.10".parse().unwrap(), Instant::now());
    assert_eq!(s.client_link_mbps(), 0);
    restart_on_new_path(&s, &config);
    assert_eq!(s.fec_percent(), 20);
    assert_eq!(s.frame_fec_percent(false), 20);
    assert_eq!(s.frame_fec_percent(true), 20);

    // An explicit `fec_percentage` is a user setting, not the wired
    // default: it stands before and after the roam.
    let mut explicit = Config::default();
    explicit.values.insert("fec_percentage".into(), "30".into());
    let s = wired_session(1000);
    configure_video_fec_on_route(&s, &explicit, |_| panic!("explicit share takes priority"))
        .unwrap();
    assert_eq!(s.fec_percent(), 30);
    assert_eq!(s.fec_ceiling(), 30);
    s.roamed("203.0.113.10".parse().unwrap(), Instant::now());
    restart_on_new_path(&s, &explicit);
    assert_eq!(s.fec_percent(), 30);
    assert_eq!(s.frame_fec_percent(false), 30);
}

#[test]
fn control_restart_backs_off_only_for_persistent_bind_failures() {
    // Transient drops keep the fast one-second restart at any count.
    assert_eq!(control_restart_delay(false, 1), Duration::from_secs(1));
    assert_eq!(control_restart_delay(false, 50), Duration::from_secs(1));
    // Bind failures double to the one-minute cap.
    let delays: Vec<_> = (1..=8)
        .map(|n| control_restart_delay(true, n).as_secs())
        .collect();
    assert_eq!(delays, [1, 2, 4, 8, 16, 32, 60, 60]);
}

#[test]
fn control_bind_failure_is_recognized_through_the_anyhow_chain() {
    for code in [10048, 10049, 98, 99] {
        let error = anyhow::Error::from(std::io::Error::from_raw_os_error(code))
            .context("binding the control socket");
        assert!(control_bind_failed(&error), "{code}");
    }
    let refused = anyhow::Error::from(std::io::Error::from_raw_os_error(10061));
    assert!(!control_bind_failed(&refused));
    assert!(!control_bind_failed(&anyhow::anyhow!("worker stopped")));
}

#[test]
fn wifi_port_rebind_preserves_pacing_but_a_new_address_drops_the_hints() {
    let f = Fixture::new();
    let mut launch = f.launch(f.client(u32::MAX), Role::Stream);
    launch.peer = "192.168.1.50".parse().unwrap();
    let s = Session::new(
        launch,
        butterpollo_media_policy::rtsp::Negotiated {
            codec: 1,
            client_wireless: true,
            wifi_keepawake_ms: 8,
            bitrate_kbps: 20_000,
            pyrowave_client_link_mbps: 100,
            ..Default::default()
        },
    );
    let config = Config::default();
    s.configure_automatic_pacing(true);
    s.video_pacing_bps(100_000_000, 30_000_000);
    let pace = || s.automatic_pacing.lock().unwrap().snapshot();
    let before = pace();
    let original = s.client_ip();
    s.roamed(original, Instant::now());
    restart_on_new_path(&s, &config);
    assert!(s.client_wireless() && s.automatic_pacing_enabled());
    assert_eq!(pace(), before);
    assert_eq!(s.client_link_mbps(), 100);
    assert_eq!(s.wifi_keepawake_ms(), 8);

    for ip in ["192.168.1.51".parse().unwrap(), original] {
        s.roamed(ip, Instant::now());
        restart_on_new_path(&s, &config);
        assert!(!s.client_wireless());
        assert!(!s.automatic_pacing_enabled());
        assert_eq!(s.client_link_mbps(), 0);
        assert_eq!(s.wifi_keepawake_ms(), 0);
    }
}

#[test]
fn only_a_lan_port_change_keeps_the_link_speed_and_lower_rate() {
    let f = Fixture::new();
    let config = Config::default();
    for (ip, local) in [("192.168.1.50", true), ("203.0.113.10", false)] {
        let mut launch = f.launch(f.client(u32::MAX), Role::Stream);
        launch.peer = ip.parse().unwrap();
        let s = Session::new(
            launch,
            butterpollo_media_policy::rtsp::Negotiated {
                codec: 1,
                bitrate_kbps: 60_000,
                configured_bitrate_kbps: 60_000,
                pyrowave_client_link_mbps: 1000,
                ..Default::default()
            },
        );
        s.configure_link_rate(true, 0);
        s.start_measured(15_000);
        let reduced = s.encoder_bitrate(true);
        assert!(reduced < 60_000);
        let ip = s.client_ip();
        let off_lan = crate::video_send::link_watch::RouteScope::of(ip).is_wan();
        s.roamed_with_scope(ip, Instant::now(), off_lan);
        restart_on_new_path(&s, &config);
        assert_eq!(s.client_link_mbps(), if local { 1000 } else { 0 });
        assert_eq!(s.automatic_pacing_enabled(), !local);
        assert_eq!(
            s.encoder_bitrate(true),
            if local { reduced } else { 60_000 }
        );
    }
}

#[test]
fn a_new_path_keeps_the_streams_packet_pacing_and_negotiated_adaptation() {
    let f = Fixture::new();
    let s = f.session(f.client(u32::MAX), Role::Stream);
    let set = |pacing: &str, adaptation: &str| {
        let mut c = f.host.config.write().unwrap();
        c.values.insert("packet_pacing".into(), pacing.into());
        c.values
            .insert("bitrate_adaptation".into(), adaptation.into());
    };
    set("always", "off");
    restart_roamed_session(&f.host, &s);
    assert!(s.automatic_pacing_enabled());
    assert!(!s.congestion_active());
    set("off", "delay");
    restart_roamed_session(&f.host, &s);
    assert_eq!(
        (s.automatic_pacing_enabled(), s.congestion_active()),
        (true, false)
    );
}

#[test]
fn a_lowered_host_cap_limits_the_encoder_even_without_adaptation() {
    let f = Fixture::new();
    let s = f.session(f.client(u32::MAX), Role::Stream);
    let set = |key: &str, value: &str| {
        f.host
            .config
            .write()
            .unwrap()
            .values
            .insert(key.into(), value.into());
    };
    set("bitrate_adaptation", "off");
    set("frame_pacing", "arrival");
    let mut current = config::video_config(&s, effective_config(&f.host, &s.launch).unwrap());
    s.configure_link_rate(false, 0);
    assert_eq!(s.encoder_bitrate(false), 20_000);
    set("max_bitrate", "5000");
    set("frame_pacing", "fixed");
    set("bitrate_adaptation", "delay");
    config::reload_video_config(&f.host, &s, &s.config, &mut current).unwrap();
    assert_eq!(current.get("frame_pacing", ""), "arrival");
    assert!(!s.congestion_active());
    assert_eq!(s.encoder_bitrate(false), 5_000);
    assert_eq!(s.apply_webrtc_bwe_bitrate(15_000), None);
    assert_eq!(s.paced_bitrate(), 5_000);
    set("max_bitrate", "0");
    config::reload_video_config(&f.host, &s, &s.config, &mut current).unwrap();
    assert_eq!(s.encoder_bitrate(false), 15_000);
    s.set_client_bitrate(18_000);
    s.rebuild_link_rate(&s.config, true, 6_000);
    assert_eq!(s.encoder_bitrate(false), 6_000);
    assert_eq!(s.apply_webrtc_bwe_bitrate(4_000), None);
    s.rebuild_link_rate(&s.config, true, 0);
    assert_eq!(s.encoder_bitrate(false), 18_000);
}

#[test]
fn a_removed_host_cap_gives_the_bitrate_back_after_a_dip_under_it() {
    let f = Fixture::new();
    let s = f.session(f.client(u32::MAX), Role::Stream);
    let cap = |kbps: &str| {
        let mut config = f.host.config.write().unwrap();
        config.values.insert("max_bitrate".into(), kbps.into());
    };
    let mut current = config::video_config(&s, effective_config(&f.host, &s.launch).unwrap());
    s.configure_link_rate(true, 0);
    cap("5000");
    config::reload_video_config(&f.host, &s, &s.config, &mut current).unwrap();
    assert_eq!(s.bitrate.load(Ordering::Acquire), 5_000);
    s.start_measured(3_000);
    let held = s.bitrate.load(Ordering::Acquire);
    assert!(held < 5_000);
    // Another limit above what the network carries changes nothing yet.
    cap("4500");
    config::reload_video_config(&f.host, &s, &s.config, &mut current).unwrap();
    assert_eq!(s.bitrate.load(Ordering::Acquire), held);
    cap("0");
    config::reload_video_config(&f.host, &s, &s.config, &mut current).unwrap();
    assert_eq!(s.bitrate.load(Ordering::Acquire), 20_000);
}

#[test]
fn a_live_host_cap_gives_the_encoder_what_a_launch_under_it_would() {
    use butterpollo_media_policy::{extensions::FecChoice, rtsp::Negotiated, stream_policy};
    let f = Fixture::new();
    for configured in [50_000, 0] {
        let start = || {
            let mut stream = Negotiated {
                configured_bitrate_kbps: configured,
                bitrate_kbps: 50_000,
                audio_quality: true,
                ..Default::default()
            };
            let config = f.host.config.read().unwrap().clone();
            if configured != 0 {
                stream.bitrate_kbps = 0;
                stream_policy::apply(&mut stream, 60_000, &config);
            }
            let s = Session::new(f.launch(f.client(u32::MAX), Role::Stream), stream);
            s.configure_fec_choice(FecChoice::Fixed(20), 20, 80);
            s.configure_link_rate(true, config::max_bitrate_kbps(&s.config, &config));
            (s, config)
        };
        let (live, mut current) = start();
        let before = live.encoder_bitrate(true);
        let mut config = f.host.config.write().unwrap();
        config.values.insert("max_bitrate".into(), "20000".into());
        drop(config);
        config::reload_video_config(&f.host, &live, &live.config, &mut current).unwrap();
        let (launched, _) = start();
        assert!(live.encoder_bitrate(false) < before);
        assert_eq!(live.encoder_bitrate(false), launched.encoder_bitrate(true));
        assert_eq!(
            live.link_rate_snapshot()["ceiling_kbps"],
            launched.link_rate_snapshot()["ceiling_kbps"]
        );
        f.host.config.write().unwrap().values.remove("max_bitrate");
        config::reload_video_config(&f.host, &live, &live.config, &mut current).unwrap();
        assert_eq!(live.encoder_bitrate(false), before);
    }
}
