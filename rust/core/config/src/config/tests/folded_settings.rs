//! Tests for folded settings (HDR request, remote monitor, disconnect behavior, updates, min QP).
use super::*;

#[test]
fn disconnected_displays_restore_by_default_and_exclusive_layouts_cannot_be_retained() {
    use std::time::Duration;
    for (text, ordinary, exclusive) in [
        ("", Some(3000), Some(3000)),
        ("dd_disconnect_behavior=restore", Some(3000), Some(3000)),
        ("dd_disconnect_behavior=invalid", Some(3000), Some(3000)),
        (
            "dd_disconnect_behavior=keep_while_paused",
            Some(7_200_000),
            Some(3000),
        ),
        (
            "dd_disconnect_behavior=keep_while_paused\ndd_paused_virtual_display_timeout_secs=0",
            None,
            Some(3000),
        ),
        (
            "dd_disconnect_behavior=keep_while_paused\ndd_paused_virtual_display_timeout_secs=20\ndd_config_revert_delay=500",
            Some(20_000),
            Some(500),
        ),
        ("dd_config_revert_delay=0", Some(0), Some(0)),
        ("dd_config_revert_delay=-1", Some(0), Some(0)),
        // Issue #92: keeping the monitors off while paused is the user's choice.
        (
            "dd_hold_layout_while_paused=true\ndd_disconnect_behavior=keep_while_paused\ndd_paused_virtual_display_timeout_secs=0",
            None,
            None,
        ),
        (
            "dd_hold_layout_while_paused=true\ndd_disconnect_behavior=keep_while_paused\ndd_paused_virtual_display_timeout_secs=60",
            Some(60_000),
            Some(60_000),
        ),
        // Restoring on disconnect still ends it after the restore delay.
        ("dd_hold_layout_while_paused=true", Some(3000), Some(3000)),
        // A value saved under the new name wins over the earlier one.
        (
            "dd_disconnect_behavior=restore\ndd_config_revert_on_disconnect=false",
            Some(3000),
            Some(3000),
        ),
    ] {
        let config = super::Config::parse(text).unwrap();
        assert_eq!(
            config.display_disconnect_delay(false),
            ordinary.map(Duration::from_millis),
            "{text}"
        );
        assert_eq!(
            config.display_disconnect_delay(true),
            exclusive.map(Duration::from_millis),
            "{text}"
        );
    }
}

/// A device whose connection was lost finds its display for a minute, whatever the layout. How
/// long displays stay is the user's choice once they made one, and longer waits stay longer.
#[test]
fn a_lost_connection_keeps_the_display_for_a_minute_unless_a_delay_was_chosen() {
    use std::time::Duration;
    for (text, ordinary, exclusive) in [
        ("", Some(60_000), Some(60_000)),
        ("dd_config_revert_delay=", Some(60_000), Some(60_000)),
        ("dd_config_revert_delay=3000", Some(3000), Some(3000)),
        ("dd_config_revert_delay=0", Some(0), Some(0)),
        ("dd_config_revert_delay=90000", Some(90_000), Some(90_000)),
        (
            "dd_disconnect_behavior=keep_while_paused",
            Some(7_200_000),
            Some(60_000),
        ),
        (
            "dd_disconnect_behavior=keep_while_paused\ndd_paused_virtual_display_timeout_secs=0",
            None,
            Some(60_000),
        ),
        // Someone who wants paused displays gone sooner gets that after a dropout too.
        (
            "dd_disconnect_behavior=keep_while_paused\ndd_paused_virtual_display_timeout_secs=20",
            Some(20_000),
            Some(20_000),
        ),
        (
            "dd_disconnect_behavior=keep_while_paused\ndd_paused_virtual_display_timeout_secs=1",
            Some(1_000),
            Some(3_000),
        ),
        // Without keeping them the time means nothing.
        (
            "dd_paused_virtual_display_timeout_secs=20",
            Some(60_000),
            Some(60_000),
        ),
    ] {
        let config = super::Config::parse(text).unwrap();
        assert_eq!(
            config.display_lost_delay(false),
            ordinary.map(Duration::from_millis),
            "{text}"
        );
        assert_eq!(
            config.display_lost_delay(true),
            exclusive.map(Duration::from_millis),
            "{text}"
        );
    }
}

/// The HDR request folds into Display HDR, one choice of four: Match the
/// stream, Always on, Always off, Don't change HDR.
#[test]
fn the_hdr_request_folds_into_display_hdr() {
    for (text, option) in [
        ("", None),
        ("dd_hdr_option = auto\n", Some("auto")),
        ("dd_hdr_request_override = force_on\n", Some("force_on")),
        (
            "dd_hdr_option = auto\ndd_hdr_request_override = force_off\n",
            Some("force_off"),
        ),
        // Don't change HDR still wins over the request, as it did.
        (
            "dd_hdr_option = disabled\ndd_hdr_request_override = force_on\n",
            Some("disabled"),
        ),
        ("dd_hdr_request_override = auto\n", None),
        ("dd_hdr_option = force_on\n", Some("force_on")),
        // Always on or off is a later choice than the request beside it.
        (
            "dd_hdr_option = force_on\ndd_hdr_request_override = force_off\n",
            Some("force_on"),
        ),
    ] {
        let c = Config::parse(text).unwrap();
        assert_eq!(
            c.values.get(HDR_OPTION).map(String::as_str),
            option,
            "{text}"
        );
        assert!(!c.values.contains_key(HDR_REQUEST), "{text}");
    }
    // Sent alone by an older console, it folds into Display HDR as held.
    let mut c = Config::default();
    change(&mut c, HDR_REQUEST, "force_off").unwrap();
    assert_eq!(c.get(HDR_OPTION, ""), "force_off");
    change(&mut c, HDR_REQUEST, "auto").unwrap();
    assert_eq!(c.get(HDR_OPTION, ""), "auto");
    let mut c = Config::parse("dd_hdr_option = disabled\n").unwrap();
    change(&mut c, HDR_REQUEST, "force_on").unwrap();
    assert_eq!(c.get(HDR_OPTION, ""), "disabled");
    assert!(!c.values.contains_key(HDR_REQUEST));
    // An empty or null request is Follow the device, as its reset was.
    for reset in [serde_json::json!(""), serde_json::Value::Null] {
        let mut c = Config::parse("dd_hdr_option = force_off\n").unwrap();
        c.update(&serde_json::Map::from_iter([(
            HDR_REQUEST.to_owned(),
            reset.clone(),
        )]))
        .unwrap();
        assert_eq!(c.get(HDR_OPTION, ""), "auto", "{reset}");
    }
    // Sent with Display HDR, both are one layer.
    let mut c = Config::parse("dd_hdr_option = disabled\n").unwrap();
    c.update(
        serde_json::json!({"dd_hdr_option": "auto", "dd_hdr_request_override": "force_on"})
            .as_object()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(c.get(HDR_OPTION, ""), "force_on");
    // Display HDR is the override; the retired name is read only to fold it.
    assert!(!override_allowed(HDR_REQUEST) && override_allowed(HDR_OPTION));
    // One layer of overrides at a time: an app's, a device block's or a
    // paired device's. A request beside the layer's own Display HDR folds
    // into it; one alone depends on the layers below and stays as saved.
    for (before, after) in [
        (
            serde_json::json!({"dd_hdr_option": "auto", "dd_hdr_request_override": "force_on"}),
            serde_json::json!({"dd_hdr_option": "force_on"}),
        ),
        (
            serde_json::json!({"dd_hdr_option": "disabled", "dd_hdr_request_override": "force_off"}),
            serde_json::json!({"dd_hdr_option": "disabled"}),
        ),
        (
            serde_json::json!({"dd_hdr_option": "auto", "dd_hdr_request_override": "auto"}),
            serde_json::json!({"dd_hdr_option": "auto"}),
        ),
        (
            serde_json::json!({"dd_hdr_option": "force_off", "dd_hdr_request_override": "force_on"}),
            serde_json::json!({"dd_hdr_option": "force_off"}),
        ),
    ] {
        let mut layer = before.as_object().unwrap().clone();
        assert!(migrate_overrides(&mut layer));
        assert_eq!(serde_json::Value::Object(layer.clone()), after, "{before}");
        assert!(!migrate_overrides(&mut layer));
    }
    for alone in ["force_on", "force_off", "auto"] {
        let mut layer = serde_json::json!({"dd_hdr_request_override": alone})
            .as_object()
            .unwrap()
            .clone();
        assert!(!migrate_overrides(&mut layer), "{alone}");
        assert_eq!(layer[HDR_REQUEST], alone);
    }
}

#[test]
fn the_remote_monitor_switches_fold_into_remove_remote_monitor() {
    use super::{Config, RemoveRemoteMonitor as R, folded_remove_remote_monitor as fold};
    assert_eq!(fold(None, None), None);
    for (end, disconnect, folded) in [
        (Some("true"), None, "stream_end"),
        (Some("false"), None, "never"),
        (None, Some("true"), "disconnect"),
        (Some("true"), Some("true"), "disconnect"),
        (Some("true"), Some("false"), "stream_end"),
        (Some("invalid"), None, "never"),
        (Some("\"true\""), Some("\"no\""), "stream_end"),
    ] {
        assert_eq!(
            fold(end, disconnect),
            Some(folded),
            "{end:?} {disconnect:?}"
        );
    }
    for (text, expected) in [
        ("", R::Never),
        ("remote_monitor_disconnect_on_stream_end=true", R::StreamEnd),
        (
            "remote_monitor_disconnect_on_client_disconnect=true",
            R::Disconnect,
        ),
        (
            "remote_monitor_disconnect_on_stream_end=true
remote_monitor_disconnect_on_client_disconnect=true",
            R::Disconnect,
        ),
        (
            "remove_remote_monitor=stream_end
remote_monitor_disconnect_on_client_disconnect=true",
            R::StreamEnd,
        ),
    ] {
        let config = Config::parse(text).unwrap();
        assert_eq!(config.remove_remote_monitor(), expected, "{text}");
        assert!(
            !config.text().contains("remote_monitor_disconnect_on"),
            "{text}"
        );
    }
    let mut config = Config::default();
    let sent = serde_json::json!({"remote_monitor_disconnect_on_stream_end": true});
    config.update(sent.as_object().unwrap()).unwrap();
    assert_eq!(config.remove_remote_monitor(), R::StreamEnd);
    // The stream's end removes the monitor for the end and for disconnect,
    // as both earlier switches on did.
    for (text, at_end) in [
        ("", false),
        ("remove_remote_monitor=stream_end", true),
        ("remove_remote_monitor=disconnect", true),
        (
            "remote_monitor_disconnect_on_stream_end=true
remote_monitor_disconnect_on_client_disconnect=true",
            true,
        ),
        ("remote_monitor_disconnect_on_client_disconnect=true", true),
    ] {
        assert_eq!(
            Config::parse(text)
                .unwrap()
                .removes_remote_monitor_at_stream_end(),
            at_end,
            "{text}"
        );
    }
    assert!(super::retired_name(
        "remote_monitor_disconnect_on_stream_end"
    ));
    assert!(super::retired_name(
        "remote_monitor_disconnect_on_client_disconnect"
    ));
    // An app's or device's overrides fold at migration where their own
    // switches decide the result: the client's disconnect on, or both saved.
    for (layer, expected) in [
        (
            serde_json::json!({"remote_monitor_disconnect_on_client_disconnect": true}),
            Some("disconnect"),
        ),
        (
            serde_json::json!({"remote_monitor_disconnect_on_stream_end": true, "remote_monitor_disconnect_on_client_disconnect": false}),
            Some("stream_end"),
        ),
        (
            serde_json::json!({"remote_monitor_disconnect_on_stream_end": false, "remote_monitor_disconnect_on_client_disconnect": false}),
            Some("never"),
        ),
        (
            serde_json::json!({"remote_monitor_disconnect_on_stream_end": true, "remove_remote_monitor": "never"}),
            Some("never"),
        ),
        (serde_json::json!({"fec_percentage": 20}), None),
    ] {
        let mut layer = layer.as_object().unwrap().clone();
        super::migrate_overrides(&mut layer);
        assert_eq!(
            layer
                .get("remove_remote_monitor")
                .and_then(serde_json::Value::as_str),
            expected,
            "{layer:?}"
        );
        assert!(!layer.contains_key("remote_monitor_disconnect_on_stream_end"));
        assert!(!layer.contains_key("remote_monitor_disconnect_on_client_disconnect"));
    }
    // One that does not decide alone stays as saved and folds over the layers
    // below when it is applied.
    for (host, layer, expected) in [
        (
            "",
            serde_json::json!({"remote_monitor_disconnect_on_stream_end": true}),
            "stream_end",
        ),
        (
            "remote_monitor_disconnect_on_client_disconnect=true",
            serde_json::json!({"remote_monitor_disconnect_on_stream_end": false}),
            "disconnect",
        ),
        (
            "remote_monitor_disconnect_on_stream_end=true",
            serde_json::json!({"remote_monitor_disconnect_on_client_disconnect": false}),
            "stream_end",
        ),
        (
            "remote_monitor_disconnect_on_stream_end=true",
            serde_json::json!({"remote_monitor_disconnect_on_stream_end": false}),
            "never",
        ),
        (
            "remote_monitor_disconnect_on_stream_end=true
remote_monitor_disconnect_on_client_disconnect=true",
            serde_json::json!({"remote_monitor_disconnect_on_client_disconnect": false}),
            "stream_end",
        ),
    ] {
        let layer = layer.as_object().unwrap().clone();
        let mut migrated = layer.clone();
        assert!(!super::migrate_overrides(&mut migrated), "{layer:?}");
        assert_eq!(migrated, layer);
        let mut applied = Config::parse(host).unwrap();
        applied.update(&migrated).unwrap();
        assert_eq!(
            applied.get("remove_remote_monitor", "never"),
            expected,
            "{host:?} {layer:?}"
        );
    }
}

// Every earlier combination of Restore displays on disconnect and Keep monitors
// off while paused, saved in the file, behaves exactly as before: how long an
// ordinary and an exclusive layout keep a disconnected display.
#[test]
fn every_earlier_disconnect_combination_keeps_its_behavior() {
    use std::time::Duration;
    let delay = Some(Duration::from_millis(3000));
    let timeout = Some(Duration::from_secs(7200));
    for (revert, hold, ordinary, exclusive) in [
        ("true", "false", delay, delay),
        ("true", "true", delay, delay),
        // Restoring off: an ordinary layout is kept, an exclusive one comes back.
        ("false", "false", timeout, delay),
        // Restoring off and the monitors held off: both are kept.
        ("false", "true", timeout, timeout),
    ] {
        let text =
            format!("dd_config_revert_on_disconnect={revert}\ndd_hold_layout_while_paused={hold}");
        let config = super::Config::parse(&text).unwrap();
        assert_eq!(config.display_disconnect_delay(false), ordinary, "{text}");
        assert_eq!(config.display_disconnect_delay(true), exclusive, "{text}");
        assert_eq!(
            config.boolean("dd_hold_layout_while_paused", false),
            hold == "true",
            "{text}"
        );
    }
}

#[test]
fn the_restore_setting_folds_into_the_disconnect_behavior_in_every_layer() {
    use super::folded_disconnect_behavior as fold;
    assert_eq!(fold(None), None);
    assert_eq!(fold(Some("false")), Some("keep_while_paused"));
    assert_eq!(fold(Some("\"no\"")), Some("keep_while_paused"));
    assert_eq!(fold(Some("true")), Some("restore"));
    assert_eq!(fold(Some("invalid")), Some("restore"));
    let mut config = super::Config::default();
    let sent = serde_json::json!({"dd_config_revert_on_disconnect": false});
    config.update(sent.as_object().unwrap()).unwrap();
    assert!(config.keeps_display_while_paused());
    assert!(!config.text().contains("dd_config_revert_on_disconnect"));
    for (layer, expected) in [
        (
            serde_json::json!({"dd_config_revert_on_disconnect": "false"}),
            Some("keep_while_paused"),
        ),
        (
            serde_json::json!({"dd_config_revert_on_disconnect": true}),
            Some("restore"),
        ),
        (
            serde_json::json!({"dd_config_revert_on_disconnect": false, "dd_disconnect_behavior": "restore"}),
            Some("restore"),
        ),
        (
            serde_json::json!({"dd_hold_layout_while_paused": true}),
            None,
        ),
        (serde_json::json!({"fec_percentage": 20}), None),
    ] {
        let mut layer = layer.as_object().unwrap().clone();
        super::migrate_overrides(&mut layer);
        assert_eq!(
            layer
                .get("dd_disconnect_behavior")
                .and_then(serde_json::Value::as_str),
            expected,
            "{layer:?}"
        );
        assert!(!layer.contains_key("dd_config_revert_on_disconnect"));
    }
    // Keep monitors off while paused is still its own setting, also per app.
    assert!(super::retired_name("dd_config_revert_on_disconnect"));
    assert!(!super::retired_name("dd_hold_layout_while_paused"));
    assert!(super::override_allowed("dd_disconnect_behavior"));
    assert!(super::override_allowed("dd_hold_layout_while_paused"));
}

/// Updates holds what Install updates automatically and an interval of 0
/// held: 0 is `off`, `auto_update` on is `install`, nothing saved is
/// `tell_me`; a value saved under Updates wins; the interval stays for any
/// other value.
#[test]
fn the_update_switches_fold_into_updates() {
    use super::{Config, UpdatesMode as U, folded_updates as fold};
    assert_eq!(fold(None, None), None);
    for (interval, auto, folded) in [
        (Some("0"), None, Some("off")),
        (Some("-1"), None, Some("off")),
        (Some("0"), Some("true"), Some("off")),
        (Some("86400"), Some("true"), Some("install")),
        (None, Some("true"), Some("install")),
        (None, Some("false"), None),
        (Some("3600"), Some("false"), None),
        (Some("soon"), None, None),
    ] {
        assert_eq!(fold(interval, auto), folded, "{interval:?} {auto:?}");
    }
    for (text, expected) in [
        ("", U::TellMe),
        ("auto_update=false", U::TellMe),
        ("auto_update=true", U::Install),
        ("update_check_interval=0", U::Off),
        ("update_check_interval=0\nauto_update=true", U::Off),
        ("update_check_interval=7200\nauto_update=true", U::Install),
        ("updates=off\nauto_update=true", U::Off),
        ("updates=tell_me\nupdate_check_interval=0", U::TellMe),
    ] {
        let config = Config::parse(text).unwrap();
        assert_eq!(config.updates(), expected, "{text}");
        assert!(!config.text().contains("auto_update"), "{text}");
    }
    // An interval other than 0 stays; Off makes it 0 for the schedule.
    let config = Config::parse("update_check_interval=7200").unwrap();
    assert_eq!(config.update_check_interval(), 7200);
    assert_eq!(config.updates(), U::TellMe);
    let config = Config::parse("update_check_interval=0\nauto_update=true").unwrap();
    assert_eq!(config.update_check_interval(), 0);
    assert!(!config.text().contains("update_check_interval"));
    assert_eq!(
        Config::parse("updates=off\nupdate_check_interval=7200")
            .unwrap()
            .update_check_interval(),
        0
    );
    // A save sent with the earlier names.
    let mut config = Config::default();
    let sent = serde_json::json!({"auto_update": true});
    config.update(sent.as_object().unwrap()).unwrap();
    assert_eq!(config.updates(), U::Install);
    let sent = serde_json::json!({"auto_update": false});
    config.update(sent.as_object().unwrap()).unwrap();
    assert_eq!(config.updates(), U::TellMe);
    let sent = serde_json::json!({"update_check_interval": 0});
    config.update(sent.as_object().unwrap()).unwrap();
    assert_eq!(config.updates(), U::Off);
    assert!(!config.text().contains("update_check_interval"));
    let sent = serde_json::json!({"update_check_interval": 86400});
    config.update(sent.as_object().unwrap()).unwrap();
    assert_eq!(config.updates(), U::TellMe);
    let sent = serde_json::json!({"auto_update": true, "updates": "off"});
    config.update(sent.as_object().unwrap()).unwrap();
    assert_eq!(config.updates(), U::Off);
    assert!(super::retired_name("auto_update"));
    assert!(!super::retired_name("update_check_interval"));
}

/// The Minimum quantizer switch folds into the minimum QPs: a switch that
/// was on keeps each saved value (the old default where none was saved), one
/// that was off (or, in a file an earlier release wrote, was not saved: off
/// was its default) leaves them out, so nothing turns on that was not on.
/// An earlier file is told by holding any setting this release folded or
/// renamed; a file without one cannot be told from this release's own, whose
/// minimum QPs apply on their own.
#[test]
fn the_minimum_quantizer_switch_folds_into_the_minimum_qps() {
    use super::Config;
    let qp = |config: &Config, key: &str| config.integer(key, 0);
    for (text, h264, hevc, av1) in [
        ("", 0, 0, 0),
        ("nvenc_enable_min_qp=false", 0, 0, 0),
        (
            "nvenc_enable_min_qp=false\nnvenc_min_qp_h264=30\nnvenc_min_qp_av1=40",
            0,
            0,
            0,
        ),
        ("nvenc_enable_min_qp=true", 19, 23, 23),
        ("nvenc_enable_min_qp=true\nnvenc_min_qp_hevc=30", 19, 30, 23),
        (
            "nvenc_enable_min_qp=true\nnvenc_min_qp_h264=0\nnvenc_min_qp_av1=51",
            0,
            23,
            51,
        ),
        // This release's own file: a QP applies without a switch.
        ("nvenc_min_qp_h264=25", 25, 0, 0),
        // An earlier file with no switch saved had it off.
        ("link_rate_adaptation=true\nnvenc_min_qp_h264=25", 0, 0, 0),
        (
            "auto_update=false\nnvenc_min_qp_hevc=30\nnvenc_min_qp_av1=40",
            0,
            0,
            0,
        ),
        // With the switch saved, it decides whatever else the file holds.
        (
            "link_rate_adaptation=true\nnvenc_enable_min_qp=true\nnvenc_min_qp_h264=25",
            25,
            23,
            23,
        ),
    ] {
        let config = Config::parse(text).unwrap();
        assert_eq!(
            [
                qp(&config, "nvenc_min_qp_h264"),
                qp(&config, "nvenc_min_qp_hevc"),
                qp(&config, "nvenc_min_qp_av1")
            ],
            [h264, hevc, av1],
            "{text}"
        );
        assert!(!config.text().contains("nvenc_enable_min_qp"), "{text}");
    }
    // A save sent with the switch.
    let mut config = Config::parse("nvenc_min_qp_hevc=30").unwrap();
    let sent = serde_json::json!({"nvenc_enable_min_qp": false});
    config.update(sent.as_object().unwrap()).unwrap();
    assert_eq!(qp(&config, "nvenc_min_qp_hevc"), 0);
    let sent = serde_json::json!({"nvenc_enable_min_qp": true});
    config.update(sent.as_object().unwrap()).unwrap();
    assert_eq!(qp(&config, "nvenc_min_qp_hevc"), 23);
    // An app's or device's overrides.
    for (layer, expected) in [
        // Off is 0 for each codec, not nothing: it overrides a host that has
        // the QPs on.
        (
            serde_json::json!({"nvenc_enable_min_qp": false, "nvenc_min_qp_h264": 30}),
            serde_json::json!({"nvenc_min_qp_h264": 0, "nvenc_min_qp_hevc": 0, "nvenc_min_qp_av1": 0}),
        ),
        (
            serde_json::json!({"nvenc_enable_min_qp": "false"}),
            serde_json::json!({"nvenc_min_qp_h264": 0, "nvenc_min_qp_hevc": 0, "nvenc_min_qp_av1": 0}),
        ),
        (
            serde_json::json!({"nvenc_enable_min_qp": "true", "nvenc_min_qp_h264": 30}),
            serde_json::json!({"nvenc_min_qp_h264": 30, "nvenc_min_qp_hevc": 23, "nvenc_min_qp_av1": 23}),
        ),
        (
            serde_json::json!({"nvenc_min_qp_hevc": 30}),
            serde_json::json!({"nvenc_min_qp_hevc": 30}),
        ),
    ] {
        let mut layer = layer.as_object().unwrap().clone();
        super::migrate_overrides(&mut layer);
        assert_eq!(serde_json::Value::Object(layer), expected);
    }
    assert!(super::retired_name("nvenc_enable_min_qp"));
    // A device with the switch off under a host with it on applies 0.
    let host = Config::parse(
        "nvenc_enable_min_qp=true
nvenc_min_qp_h264=21",
    )
    .unwrap();
    assert_eq!(qp(&host, "nvenc_min_qp_h264"), 21);
    let mut layer = serde_json::json!({"nvenc_enable_min_qp": false})
        .as_object()
        .unwrap()
        .clone();
    super::migrate_overrides(&mut layer);
    let mut stream = host.clone();
    stream.update(&layer).unwrap();
    assert_eq!(
        [
            qp(&stream, "nvenc_min_qp_h264"),
            qp(&stream, "nvenc_min_qp_hevc"),
            qp(&stream, "nvenc_min_qp_av1")
        ],
        [0, 0, 0]
    );
    // The host's own are untouched.
    assert_eq!(qp(&host, "nvenc_min_qp_hevc"), 23);
}

#[test]
fn per_source_library_sync_override_passes_check_saved_when_shared_sync_is_off() {
    use super::Config;
    let mut config = Config::parse("library_auto_sync=false").unwrap();
    let sent = serde_json::json!({"steam_auto_sync": true});
    config.update(sent.as_object().unwrap()).unwrap();
    config
        .check_saved([&"steam_auto_sync".to_string()])
        .unwrap();
    assert!(config.boolean("steam_auto_sync", false));
    assert!(!config.boolean("library_auto_sync", true));

    // Actual comment/unclosed syntax is still rejected.
    let mut bad = Config::default();
    let sent = serde_json::json!({"sunshine_name": "Desk # 1"});
    bad.update(sent.as_object().unwrap()).unwrap();
    assert!(bad.check_saved([&"sunshine_name".to_string()]).is_err());
}

#[test]
fn v7_0_config_with_playnite_focus_exit_on_first_preserves_min_qp_and_library_sync() {
    use super::Config;
    for exit_on_first in ["false", "true"] {
        let text = format!(
            "playnite_focus_exit_on_first = {exit_on_first}\n\
             nvenc_min_qp_hevc = 22\n\
             library_auto_sync = false\n"
        );
        let config = Config::parse(&text).unwrap();
        assert_eq!(config.integer("nvenc_min_qp_hevc", 0), 22, "{text}");
        assert!(!config.boolean("library_auto_sync", true), "{text}");
        assert!(
            !config.boolean("steam_auto_sync", config.boolean("library_auto_sync", true)),
            "{text}"
        );
        assert!(
            !config.boolean(
                "playnite_auto_sync",
                config.boolean("library_auto_sync", true)
            ),
            "{text}"
        );
        assert!(!config.values.contains_key("steam_auto_sync"), "{text}");
        assert!(!config.values.contains_key("playnite_auto_sync"), "{text}");
        assert!(
            !config.values.contains_key("playnite_focus_exit_on_first"),
            "{text}"
        );
    }
}

#[test]
fn dd_activate_virtual_display_folds_into_virtual_display_mode_across_layers() {
    use super::{Config, migrate_app, migrate_overrides};
    // Host config: true + unset/disabled -> per_client; existing active mode stays.
    for (text, expected_mode) in [
        ("dd_activate_virtual_display=true", Some("per_client")),
        (
            "virtual_display_mode=disabled\ndd_activate_virtual_display=true",
            Some("per_client"),
        ),
        (
            "virtual_display_mode=shared\ndd_activate_virtual_display=true",
            Some("shared"),
        ),
        (
            "virtual_display_mode=per_client\ndd_activate_virtual_display=true",
            Some("per_client"),
        ),
        (
            "virtual_display_mode=disabled\ndd_activate_virtual_display=false",
            Some("disabled"),
        ),
        ("dd_activate_virtual_display=false", None),
    ] {
        let cfg = Config::parse(text).unwrap();
        assert!(
            !cfg.values.contains_key("dd_activate_virtual_display"),
            "{text}"
        );
        assert_eq!(
            cfg.values.get("virtual_display_mode").map(String::as_str),
            expected_mode,
            "{text}"
        );
    }
    // Override layers with both keys (or false) fold eagerly; a standalone
    // `dd_activate_virtual_display = true` waits for `fold_layer` so a base
    // `virtual_display_mode = shared` is never downgraded to `per_client`.
    let mut layer_with_disabled = serde_json::json!({
        "virtual_display_mode": "disabled",
        "dd_activate_virtual_display": true
    })
    .as_object()
    .unwrap()
    .clone();
    assert!(migrate_overrides(&mut layer_with_disabled));
    assert!(!layer_with_disabled.contains_key("dd_activate_virtual_display"));
    assert_eq!(layer_with_disabled["virtual_display_mode"], "per_client");

    let mut standalone_on = serde_json::json!({"dd_activate_virtual_display": true})
        .as_object()
        .unwrap()
        .clone();
    assert!(!migrate_overrides(&mut standalone_on));
    let shared_host = Config::parse("virtual_display_mode=shared").unwrap();
    let mut over_shared = standalone_on.clone();
    shared_host.fold_layer(&mut over_shared);
    assert!(!over_shared.contains_key("dd_activate_virtual_display"));
    assert!(!over_shared.contains_key("virtual_display_mode"));

    let disabled_host = Config::parse("virtual_display_mode=disabled").unwrap();
    let mut over_disabled = standalone_on;
    disabled_host.fold_layer(&mut over_disabled);
    assert!(!over_disabled.contains_key("dd_activate_virtual_display"));
    assert_eq!(over_disabled["virtual_display_mode"], "per_client");

    // App migration also updates top-level virtual-display-mode=disabled when forced on,
    // and preserves top-level virtual-display-mode=shared without downgrading to per_client.
    let mut app = serde_json::json!({
        "name": "Game",
        "virtual-display-mode": "disabled",
        "config-overrides": {"dd_activate_virtual_display": true}
    });
    assert!(migrate_app(app.as_object_mut().unwrap()));
    assert_eq!(app["virtual-display-mode"], "per_client");
    assert_eq!(
        app["config-overrides"]["virtual_display_mode"],
        "per_client"
    );
    assert!(
        app["config-overrides"]
            .get("dd_activate_virtual_display")
            .is_none()
    );

    let mut shared_app = serde_json::json!({
        "name": "SharedGame",
        "virtual-display-mode": "shared",
        "config-overrides": {"dd_activate_virtual_display": true}
    });
    assert!(migrate_app(shared_app.as_object_mut().unwrap()));
    assert_eq!(shared_app["virtual-display-mode"], "shared");
    assert!(
        shared_app["config-overrides"]
            .get("dd_activate_virtual_display")
            .is_none()
    );
    assert!(
        shared_app["config-overrides"]
            .get("virtual_display_mode")
            .is_none()
    );

    // Live patch over a host with virtual_display_mode=shared preserves shared.
    let mut shared_host = Config::parse("virtual_display_mode=shared").unwrap();
    let patch = serde_json::json!({"dd_activate_virtual_display": true});
    shared_host.update(patch.as_object().unwrap()).unwrap();
    assert_eq!(shared_host.virtual_display_mode(true), "shared");
}

#[test]
fn restore_hotkey_modifiers_fold_into_single_chord_string() {
    use super::Config;
    for (text, expected) in [
        (
            "dd_snapshot_restore_hotkey=F9\ndd_snapshot_restore_hotkey_modifiers=ctrl+alt",
            Some("Ctrl+Alt+F9"),
        ),
        (
            "dd_snapshot_restore_hotkey=F9\ndd_snapshot_restore_hotkey_modifiers=default",
            Some("Ctrl+Alt+Shift+F9"),
        ),
        (
            "dd_snapshot_restore_hotkey=F9\ndd_snapshot_restore_hotkey_modifiers=none",
            Some("None+F9"),
        ),
        (
            "dd_snapshot_restore_hotkey=Win+F12\ndd_snapshot_restore_hotkey_modifiers=ctrl+alt",
            Some("Win+F12"),
        ),
        ("dd_snapshot_restore_hotkey_modifiers=ctrl+alt", None),
        ("dd_snapshot_restore_hotkey=F9", Some("F9")),
    ] {
        let cfg = Config::parse(text).unwrap();
        assert!(
            !cfg.values
                .contains_key("dd_snapshot_restore_hotkey_modifiers"),
            "{text}"
        );
        assert_eq!(
            cfg.values
                .get("dd_snapshot_restore_hotkey")
                .map(String::as_str),
            expected,
            "{text}"
        );
    }
    // Live patch carrying legacy modifiers folds against the saved key.
    let mut cfg = Config::parse("dd_snapshot_restore_hotkey=F9").unwrap();
    let patch = serde_json::json!({"dd_snapshot_restore_hotkey_modifiers": "win+shift"});
    cfg.update(patch.as_object().unwrap()).unwrap();
    assert_eq!(cfg.get("dd_snapshot_restore_hotkey", ""), "Shift+Win+F9");
}

#[test]
fn motion_and_touchpad_as_ds4_fold_into_auto_dualsense_features() {
    use super::{Config, migrate_overrides};
    for (text, expected) in [
        ("", true),
        ("motion_as_ds4=false\ntouchpad_as_ds4=false", false),
        ("motion_as_ds4=false\ntouchpad_as_ds4=true", true),
        ("motion_as_ds4=true\ntouchpad_as_ds4=false", true),
        ("motion_as_ds4=false", true),
        ("touchpad_as_ds4=false", true),
        (
            "auto_dualsense_features=false\nmotion_as_ds4=true\ntouchpad_as_ds4=true",
            false,
        ),
    ] {
        let cfg = Config::parse(text).unwrap();
        assert!(!cfg.values.contains_key("motion_as_ds4"), "{text}");
        assert!(!cfg.values.contains_key("touchpad_as_ds4"), "{text}");
        assert_eq!(cfg.auto_dualsense_features(), expected, "{text}");
    }
    // Override migration: both false -> decided false; single true -> decided true; single false waits for layer below.
    let mut both_false = serde_json::json!({"motion_as_ds4": false, "touchpad_as_ds4": false})
        .as_object()
        .unwrap()
        .clone();
    assert!(migrate_overrides(&mut both_false));
    assert_eq!(both_false["auto_dualsense_features"], false);
    assert!(!both_false.contains_key("motion_as_ds4"));
    assert!(!both_false.contains_key("touchpad_as_ds4"));

    let mut single_false = serde_json::json!({"motion_as_ds4": false})
        .as_object()
        .unwrap()
        .clone();
    assert!(!migrate_overrides(&mut single_false));
    let host_off = Config::parse("auto_dualsense_features=false").unwrap();
    host_off.fold_layer(&mut single_false);
    assert_eq!(single_false["auto_dualsense_features"], false);
}

#[test]
fn nvenc_high_refresh_folds_into_nvenc_twopass_without_shadowing_explicit_choices() {
    use super::{Config, migrate_overrides};
    for (text, expected) in [
        ("nvenc_high_refresh=true", Some("below_120")),
        ("nvenc_high_refresh=false", None),
        (
            "nvenc_high_refresh=true\nstream_preset=Lowest Latency",
            None,
        ),
        (
            "nvenc_high_refresh=true\nnvenc_twopass=full_res",
            Some("full_res"),
        ),
        (
            "nvenc_high_refresh=true\nnvenc_twopass=quarter_res",
            Some("quarter_res"),
        ),
        (
            "nvenc_high_refresh=true\nstream_preset=lowest_latency",
            None,
        ),
    ] {
        let cfg = Config::parse(text).unwrap();
        assert!(!cfg.values.contains_key("nvenc_high_refresh"), "{text}");
        assert_eq!(
            cfg.values.get("nvenc_twopass").map(String::as_str),
            expected,
            "{text}"
        );
    }
    // Override with explicit nvenc_twopass or lowest_latency folds eagerly.
    let mut override_with_tp =
        serde_json::json!({"nvenc_high_refresh": true, "nvenc_twopass": "full_res"})
            .as_object()
            .unwrap()
            .clone();
    assert!(migrate_overrides(&mut override_with_tp));
    assert_eq!(override_with_tp["nvenc_twopass"], "full_res");
    assert!(!override_with_tp.contains_key("nvenc_high_refresh"));

    // Standalone `nvenc_high_refresh = true` waits for `fold_layer` so an explicit
    // host `nvenc_twopass` or `stream_preset = lowest_latency` is never shadowed.
    let mut override_on = serde_json::json!({"nvenc_high_refresh": true})
        .as_object()
        .unwrap()
        .clone();
    assert!(!migrate_overrides(&mut override_on));

    let mut over_default = override_on.clone();
    Config::default().fold_layer(&mut over_default);
    assert_eq!(over_default["nvenc_twopass"], "below_120");
    assert!(!over_default.contains_key("nvenc_high_refresh"));

    let mut over_lowest = override_on.clone();
    Config::parse("stream_preset=lowest_latency")
        .unwrap()
        .fold_layer(&mut over_lowest);
    assert!(!over_lowest.contains_key("nvenc_twopass"));
    assert!(!over_lowest.contains_key("nvenc_high_refresh"));

    let mut over_full = override_on;
    Config::parse("nvenc_twopass=full_res")
        .unwrap()
        .fold_layer(&mut over_full);
    assert!(!over_full.contains_key("nvenc_twopass"));
    assert!(!over_full.contains_key("nvenc_high_refresh"));

    // Turning off high refresh over a layer with below_120 restores quarter_res.
    let mut override_off = serde_json::json!({"nvenc_high_refresh": false})
        .as_object()
        .unwrap()
        .clone();
    assert!(!migrate_overrides(&mut override_off));
    let below = Config::parse("nvenc_twopass=below_120").unwrap();
    below.fold_layer(&mut override_off);
    assert_eq!(override_off["nvenc_twopass"], "quarter_res");
}

#[test]
fn remote_takeover_switches_fold_into_remote_takeover_confirm() {
    use super::{Config, RemoteTakeoverConfirm as C, migrate_overrides};
    let terminate = "remote_monitor_terminate_on_first_request";
    let replace = "remote_monitor_confirm_app_replacement";
    let key = "remote_takeover_confirm";
    let cases = [
        (false, true, "always", C::Always),
        (false, false, "quit_only", C::QuitOnly),
        (true, true, "replace_only", C::ReplaceOnly),
        (true, false, "never", C::Never),
    ];
    for (instant, confirm, name, expected) in cases {
        let cfg = Config::parse(&format!("{terminate}={instant}\n{replace}={confirm}")).unwrap();
        assert!(!cfg.values.contains_key(terminate));
        assert!(!cfg.values.contains_key(replace));
        cfg.validate_catalog_values().unwrap();
        assert_eq!(cfg.remote_takeover_confirm(), expected);
        assert_eq!(expected.confirms_quit(), !instant);
        assert_eq!(expected.confirms_replacement(), confirm);

        let mut both = serde_json::json!({(terminate): instant, (replace): confirm});
        assert!(migrate_overrides(both.as_object_mut().unwrap()));
        assert_eq!(both, serde_json::json!({(key): name}));

        for value in [false, true] {
            for (field, quit, replacement) in
                [(terminate, !value, confirm), (replace, !instant, value)]
            {
                let mut partial = serde_json::json!({(field): value});
                let layer = partial.as_object_mut().unwrap();
                assert!(!migrate_overrides(layer));
                cfg.fold_layer(layer);
                let folded = layer[key].as_str().unwrap();
                let result = Config::parse(&format!("{key}={folded}"))
                    .unwrap()
                    .remote_takeover_confirm();
                assert_eq!(result.confirms_quit(), quit, "{field}={value} over {name}");
                assert_eq!(
                    result.confirms_replacement(),
                    replacement,
                    "{field}={value} over {name}"
                );
            }
        }
    }
    for (text, expected) in [
        ("", C::Always),
        (
            "remote_monitor_terminate_on_first_request=true",
            C::ReplaceOnly,
        ),
        ("remote_monitor_confirm_app_replacement=false", C::QuitOnly),
        (
            "remote_takeover_confirm=always\nremote_monitor_confirm_app_replacement=false",
            C::Always,
        ),
    ] {
        assert_eq!(
            Config::parse(text).unwrap().remote_takeover_confirm(),
            expected
        );
    }
}

#[test]
fn retired_removed_keys_warn_once_and_are_dropped_from_config_and_overrides() {
    use super::{Config, migrate_overrides, removed};
    for key in [
        "pyrowave_critical_fec_percentage",
        "limit_framerate",
        "nvenc_h264_cavlc",
        "amd_coder",
    ] {
        assert!(removed(key), "{key}");
        let (cfg, retired) = Config::parse_retiring(&format!("{key} = true\n")).unwrap();
        assert!(!cfg.values.contains_key(key), "{key}");
        assert!(retired.iter().any(|entry| entry.key == key), "{key}");
        let mut layer = serde_json::json!({ (key): true })
            .as_object()
            .unwrap()
            .clone();
        assert!(migrate_overrides(&mut layer), "{key}");
        assert!(!layer.contains_key(key), "{key}");
    }
}
