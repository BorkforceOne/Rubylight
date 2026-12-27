//! A tip from its streams to the PC's settings and back again.
use super::*;
use crate::config::Store;
use rubylight_native_api::advice::{Kind, Setup};

const DAY: u64 = 24 * 60 * 60;
const START: u64 = 1_796_083_200;
const DISPLAY: (u32, u32, u32) = (2560, 1440, 60);

fn host(id: &str) -> HostRecord {
    HostRecord {
        unique_id: id.into(),
        ..HostRecord::default()
    }
}

fn wifi() -> Network {
    Network {
        wifi: true,
        ssid: Some("Home".into()),
        ..Network::default()
    }
}

fn settings(host: &HostRecord) -> Settings {
    host.settings(&Settings {
        bitrate_kbps: 20_000,
        ..Settings::default()
    })
}

fn offered(host: &HostRecord) -> Here {
    here(
        &settings(host),
        &[Codec::H264, Codec::Hevc, Codec::Av1],
        DISPLAY,
        false,
    )
}

/// One more stream from `host`, with its settings as they are, on day `day`.
fn play(tips: &mut Tips, host: &HostRecord, day: u64, lossy: u16) {
    let settings = settings(host);
    tips.add(Ran {
        record: Record {
            seconds: 1_800,
            setup: Setup {
                codec: Codec::Hevc,
                width: 2560,
                height: 1440,
                fps: 60,
                hdr: false,
                bitrate_kbps: settings.bitrate_kbps,
                pacing: Pacing::Latency,
            },
            decode_ms: Some(5.0),
            uneven: Some(0),
            lossy: Some(lossy),
            room_kbps: Some(60_000),
            ..Record::default()
        },
        decoder: "vaapi",
        host,
        address: "192.0.2.10",
        network: &wifi(),
        display: DISPLAY,
        settings: &settings,
        game: None,
        now: START + day * DAY,
    });
}

/// A PC whose Wi-Fi has room for 40 Mbps, and the tip that says so.
fn with_tip(mut pc: HostRecord) -> (Tips, HostRecord, Finding, u64) {
    let mut tips = Tips::default();
    pc.name = "Den PC".into();
    for day in 0..4 {
        play(&mut tips, &pc, day, 0);
    }
    let now = START + 3 * DAY;
    let finding = tips.show(&offered(&pc), now).expect("a tip");
    assert_eq!(finding.kind, Kind::Room);
    (tips, pc, finding, now)
}

fn bitrate(host: &HostRecord) -> Option<&Value> {
    own_value(host, "bitrate_kbps")
}

fn saved_trial(tag: &str, automatic: bool) -> (Store, HostRecord) {
    let dir = std::env::temp_dir().join(format!(
        "nightjar-disable-tips-{tag}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Store::at(dir).unwrap();
    let (mut tips, mut pc, finding, now) = with_tip(host("a"));
    if automatic {
        assert!(tips.apply_automatic(&finding, &Settings::default(), &mut pc, now));
    } else {
        assert!(tips.answer(&finding, Answer::Accept, &mut pc, now));
    }
    tips.close();
    store.edit_tips(|book| *book = tips).unwrap();
    store.save_hosts(&[host("b"), pc.clone()]).unwrap();
    (store, pc)
}

#[test]
fn disabling_tips_restores_the_closed_automatic_trial_in_memory_and_on_disk() {
    let (store, mut pc) = saved_trial("closed", true);
    write(&mut pc, "hdr", Some(Value::from(true)));
    write(&mut pc, "frame_pacing", Some(Value::from("Ultra")));
    store.save_hosts(&[host("b"), pc.clone()]).unwrap();
    store.disable_tips(std::iter::once(&mut pc)).unwrap();
    assert_eq!(bitrate(&pc), None);
    assert_eq!(own_value(&pc, "hdr"), Some(&Value::from(true)));
    let rows: Value =
        serde_json::from_slice(&std::fs::read(store.dir().join("hosts.json")).unwrap()).unwrap();
    assert_eq!(rows[1]["settings"]["frame_pacing_ultra"], true);
    let reopened = Store::at(store.dir().to_owned()).unwrap();
    assert_eq!(reopened.hosts(), vec![host("b"), pc]);
    assert!(!store.dir().join("tips.json").exists());
    std::fs::remove_dir_all(store.dir()).unwrap();
}

#[test]
fn disabling_tips_keeps_accepted_tips_and_manual_edits_even_from_another_window() {
    for (tag, auto) in [("accepted", false), ("edited", true)] {
        let (store, mut pc) = saved_trial(tag, auto);
        let mut other = pc.clone();
        if auto {
            write(&mut other, "bitrate_kbps", Some(Value::from(33_000)));
            let window = Store::at(store.dir().to_owned()).unwrap();
            window.save_hosts(&[host("b"), other.clone()]).unwrap();
        }
        store.disable_tips(std::iter::once(&mut pc)).unwrap();
        // A later save from this window must not claim ownership of the restored value.
        pc.alias = Some("Desk".into());
        store.save_hosts(&[host("b"), pc]).unwrap();
        assert_eq!(bitrate(&store.hosts()[1]), bitrate(&other));
        assert!(!store.dir().join("tips.json").exists());
        std::fs::remove_dir_all(store.dir()).unwrap();
    }
}

#[test]
fn selecting_manual_at_the_trial_rate_keeps_that_rate_when_tips_are_disabled() {
    let (store, mut pc) = saved_trial("manual", true);
    write(&mut pc, "lower_bitrate", Some(Value::from("keep")));
    store.save_hosts(&[host("b"), pc.clone()]).unwrap();
    assert!(!store.tips().undo_failed_trial(&mut pc, START + 4 * DAY));
    store.disable_tips(std::iter::once(&mut pc)).unwrap();
    assert_eq!(bitrate(&pc), Some(&Value::from(40_000)));
    assert_eq!(store.hosts()[1], pc);
    assert!(!store.dir().join("tips.json").exists());
    std::fs::remove_dir_all(store.dir()).unwrap();
}

/// Make the store refuse writes to hosts.json, with the original file still readable on restart.
fn refuse_pc_write(store: &Store) {
    let path = store.dir().join("hosts.json");
    let saved = std::fs::read(&path).unwrap();
    // Let this window see an unreadable PC list. It must refuse all further writes to it.
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(store.hosts().is_empty());
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, saved).unwrap();
}

#[test]
fn disabling_with_a_failed_write_retries_before_any_pc_answers_on_the_next_start() {
    let (store, mut pc) = saved_trial("full", true);
    refuse_pc_write(&store);
    assert!(store.disable_tips(std::iter::once(&mut pc)).is_err());
    assert_eq!(bitrate(&pc), Some(&Value::from(40_000)));
    assert!(matches!(store.tips().pending(), Some((_, true))));
    let reopened = Store::at(store.dir().to_owned()).unwrap();
    reopened.disable_tips(std::iter::empty()).unwrap();
    assert_eq!(reopened.hosts()[1].settings, None);
    assert!(!store.dir().join("tips.json").exists());
    std::fs::remove_dir_all(store.dir()).unwrap();
}

#[test]
fn desktop_and_webos_video_recovery_keep_the_trial_until_the_pc_write_succeeds() {
    let (store, mut pc) = saved_trial("video", true);
    let base = Settings::default();
    let mut active = pc.settings(&base);
    active.fps = 120;
    let retry = |store: &Store, pc: &mut HostRecord, active: &mut Settings| {
        store.undo_failed_stream_tip(
            pc,
            ("game", 7),
            &base,
            active.bitrate_kbps,
            active,
            START + 4 * DAY,
        )
    };
    let original = store.tips();
    refuse_pc_write(&store);
    assert!(retry(&store, &mut pc, &mut active).is_err());
    assert_eq!(store.tips(), original);
    assert_eq!(active.bitrate_kbps, 40_000);
    assert_eq!(bitrate(&pc), Some(&Value::from(40_000)));
    let restart = Store::at(store.dir().to_owned()).unwrap();
    let mut saved = restart.hosts().remove(1);
    assert_eq!(saved, pc);
    assert!(retry(&restart, &mut saved, &mut active).unwrap());
    assert_eq!(active.bitrate_kbps, base.bitrate_kbps);
    assert_eq!(active.fps, 120);
    assert_eq!(saved.settings, None);
    let again = Store::at(store.dir().to_owned()).unwrap();
    assert_eq!(again.hosts(), vec![host("b"), saved.clone()]);
    assert!(again.tips().pending().is_none());
    assert!(!retry(&again, &mut saved, &mut active).unwrap());
    std::fs::remove_dir_all(store.dir()).unwrap();
}

#[test]
fn a_capped_or_automatic_stream_cannot_undo_a_hidden_fixed_pc_trial() {
    let (store, mut pc) = saved_trial("mobile", true);
    let base = Settings::default();
    let mut active = pc.settings(&base);
    let original = store.tips();
    let now = START + 4 * DAY;
    for used in [10_000, 0] {
        assert!(
            !store
                .undo_failed_stream_tip(&mut pc, ("game", 7), &base, used, &mut active, now)
                .unwrap()
        );
        assert_eq!(active.bitrate_kbps, 40_000);
        assert_eq!(bitrate(&pc), Some(&Value::from(40_000)));
        assert_eq!(store.tips(), original);
    }
    let reopened = Store::at(store.dir().to_owned()).unwrap();
    assert_eq!(reopened.hosts()[1], pc);
    assert_eq!(reopened.tips(), original);
    assert!(
        reopened
            .undo_failed_stream_tip(&mut pc, ("game", 7), &base, 40_000, &mut active, now)
            .unwrap()
    );
    assert_eq!(bitrate(&pc), None);
    std::fs::remove_dir_all(store.dir()).unwrap();
}

#[test]
fn video_recovery_leaves_another_windows_newer_manual_setting_alone() {
    for pinned in [false, true] {
        let (store, mut pc) = saved_trial("newer", true);
        let base = Settings::default();
        let mut active = pc.settings(&base);
        let window = Store::at(store.dir().to_owned()).unwrap();
        let mut other = pc.clone();
        if pinned {
            write(&mut other, "lower_bitrate", Some(Value::from("keep")));
        } else {
            write(&mut other, "bitrate_kbps", Some(Value::from(33_000)));
        }
        window.save_hosts(&[host("b"), other.clone()]).unwrap();
        assert!(
            !store
                .undo_failed_stream_tip(
                    &mut pc,
                    ("game", 7),
                    &base,
                    active.bitrate_kbps,
                    &mut active,
                    START + 4 * DAY
                )
                .unwrap()
        );
        assert_eq!(active.bitrate_kbps, 40_000);
        assert_eq!(window.hosts()[1], other);
        std::fs::remove_dir_all(store.dir()).unwrap();
    }
}

#[test]
fn undo_can_restore_a_trial_that_was_only_applied_in_this_window() {
    let (store, mut pc) = saved_trial("unsaved", true);
    let mut before = pc.clone();
    before.settings = None;
    store.save_hosts(&[host("b"), before.clone()]).unwrap();
    refuse_pc_write(&store);
    assert!(
        store
            .restore_tip(&mut pc, |tips, host| tips.undo(host, START + 4 * DAY))
            .unwrap()
    );
    assert_eq!(pc, before);
    let restart = Store::at(store.dir().to_owned()).unwrap();
    assert_eq!(restart.hosts()[1], pc);
    assert!(restart.tips().pending().is_none());
    std::fs::remove_dir_all(store.dir()).unwrap();
}

#[test]
fn home_can_still_take_back_a_change_after_a_failed_pc_save() {
    for missed in [false, true] {
        let (store, mut pc) = saved_trial("home", true);
        let mut tips = store.tips();
        if missed {
            for day in 4..8 {
                play(&mut tips, &pc, day, 60);
            }
            store.edit_tips(|book| *book = tips.clone()).unwrap();
        }
        let undo = |tips: &mut Tips, pc: &mut HostRecord| {
            let now = START + 7 * DAY;
            if !missed {
                return tips.undo(pc, now);
            }
            let back = tips.show(&offered(pc), now).unwrap();
            assert!(back.missed);
            tips.answer(&back, Answer::Accept, pc, now)
        };
        refuse_pc_write(&store);
        assert!(store.restore_tip(&mut pc, undo).is_err());
        let restart = Store::at(store.dir().to_owned()).unwrap();
        assert_eq!(restart.tips(), tips);
        assert_eq!(restart.hosts()[1], pc);
        assert!(restart.restore_tip(&mut pc, undo).unwrap());
        assert_eq!(pc.settings, None);
        assert_eq!(restart.hosts()[1], pc);
        assert!(restart.tips().pending().is_none());
        std::fs::remove_dir_all(store.dir()).unwrap();
    }
}

#[test]
fn a_temporary_read_error_cannot_let_a_speed_test_erase_an_undo() {
    let (store, pc) = saved_trial("speed", true);
    let original = store.tips();
    let path = store.dir().join("tips.json");
    let saved = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(
        store
            .edit_tips(|tips| { tips.tested(&pc, "192.0.2.10", &wifi(), 15.0, START + 4 * DAY) })
            .is_err()
    );
    std::fs::remove_dir(&path).unwrap();
    std::fs::write(&path, saved).unwrap();
    assert_eq!(Store::at(store.dir().to_owned()).unwrap().tips(), original);
    std::fs::remove_dir_all(store.dir()).unwrap();
}

#[test]
fn a_connection_test_before_the_first_stream_supplies_a_private_cold_start() {
    let mut pc = host("a");
    pc.address = "192.0.2.10".into();
    let mut tips = Tips::default();
    tips.tested(&pc, &pc.address, &wifi(), 15.0, START);
    tips.tested(&pc, &pc.address, &wifi(), f64::NAN, START);
    let saved = serde_json::to_string(&tips).unwrap();
    assert!(!saved.contains("Home") && !saved.contains("192.0.2"));
    let tips = Tips::read(&saved);
    let start = |pc: &HostRecord, network: &Network| tips.start(pc, network, 50_000, START + 10);
    assert_eq!(start(&pc, &wifi()), 10_000);
    let away = Network {
        ssid: Some("Other".into()),
        ..wifi()
    };
    assert_eq!(start(&pc, &away), 50_000);
    assert_eq!(start(&pc, &Network::default()), 50_000);
    assert_eq!(tips.start(&pc, &wifi(), 50_000, START + 3601), 50_000);
    pc.unique_id = "b".into();
    assert_eq!(start(&pc, &wifi()), 50_000);
}

#[test]
fn a_saved_stream_also_supplies_a_cold_start() {
    let mut pc = host("a");
    pc.address = "192.0.2.10".into();
    let mut tips = Tips::default();
    play(&mut tips, &pc, 0, 0);
    let tips = Tips::read(&serde_json::to_string(&tips).unwrap());
    assert_eq!(tips.start(&pc, &wifi(), 80_000, START + 10), 40_000);
    assert_eq!(tips.start(&pc, &wifi(), 6_000, START + 10), 6_000);
}

#[test]
fn automatic_tips_check_the_picker_and_only_their_own_change_can_roll_back_on_failure() {
    let (mut tips, mut pc, finding, now) = with_tip(host("a"));
    let auto = Settings::default();
    assert!(!tips.apply_automatic(&finding, &settings(&pc), &mut pc, now));
    let keep = Settings {
        lower_bitrate: nightjar_policy::choices::LowerBitrate::Keep,
        ..auto.clone()
    };
    assert!(!tips.apply_automatic(&finding, &keep, &mut pc, now));
    assert!(tips.apply_automatic(&finding, &auto, &mut pc, now));
    let mut again = Tips::read(&serde_json::to_string(&tips).unwrap());
    assert_eq!(again.just_changed(&pc), Some(finding.change));
    assert!(!again.undo_failed_trial(&mut host("b"), now));
    assert!(again.undo_failed_trial(&mut pc, now));
    assert_eq!(pc.settings, None);
    assert!(!again.undo_failed_trial(&mut pc, now));
    let (mut tips, mut pc, finding, now) = with_tip(host("a"));
    assert!(tips.answer(&finding, Answer::Accept, &mut pc, now));
    assert!(!tips.undo_failed_trial(&mut pc, now));
    assert_eq!(bitrate(&pc), Some(&Value::from(40_000)));
}

#[test]
fn failed_video_puts_only_the_trial_back_in_the_pc_and_the_retry() {
    let (mut tips, mut pc, finding, now) = with_tip(host("a"));
    let base = Settings::default();
    assert!(tips.apply_automatic(&finding, &base, &mut pc, now));
    let mut active = pc.settings(&base);
    active.fps = 120;
    active.bitrate_kbps = 17_000;
    assert!(!tips.undo_failed_stream(&mut pc, ("game", 7), &base, &mut active, now));
    assert_eq!(active.bitrate_kbps, 17_000);
    active.bitrate_kbps = 40_000;
    assert!(tips.undo_failed_stream(&mut pc, ("game", 7), &base, &mut active, now));
    assert_eq!(active.bitrate_kbps, base.bitrate_kbps);
    assert_eq!(active.fps, 120);
    assert_eq!(pc.settings, None);
}

#[test]
fn automatic_rights_are_independent_and_never_include_router_or_unhelpful_tips() {
    let (_, _, mut finding, _) = with_tip(host("a"));
    let settings = Settings {
        bitrate_kbps: 20_000,
        ..Settings::default()
    };
    assert!(!Tips::automatic(&settings, &finding));
    finding.change = Change::Codec {
        from: Codec::Av1,
        to: Codec::Hevc,
    };
    assert!(Tips::automatic(&settings, &finding));
    let fixed = Settings {
        codec: CodecPreference::Av1,
        fps: 90,
        ..Settings::default()
    };
    assert!(!Tips::automatic(&fixed, &finding));
    finding.change = Change::FrameRate { from: 90, to: 60 };
    assert!(!Tips::automatic(&fixed, &finding));
    assert!(Tips::automatic(&settings, &finding));
    finding.missed = true;
    assert!(!Tips::automatic(&settings, &finding));
    finding.change = Change::Router;
    finding.missed = false;
    assert!(!Tips::automatic(&settings, &finding));
}

#[test]
fn accept_writes_the_pcs_own_setting_and_undo_leaves_no_trace() {
    let (mut tips, mut pc, finding, now) = with_tip(host("a"));
    assert!(tips.answer(&finding, Answer::Accept, &mut pc, now));
    assert_eq!(bitrate(&pc), Some(&Value::from(40_000)));
    assert_eq!(settings(&pc).bitrate_kbps, 40_000);
    assert!(tips.undoable(&pc).is_some());
    assert!(tips.undoable(&host("b")).is_none());
    assert_eq!(tips.peek(&offered(&pc), now), None);
    assert!(tips.undo(&mut pc, now));
    assert_eq!(pc.settings, None, "the PC follows the main settings again");
    assert!(!tips.undo(&mut pc, now), "once");
}

#[test]
fn what_was_changed_is_said_until_it_is_closed() {
    let (mut tips, mut pc, finding, now) = with_tip(host("a"));
    assert!(tips.answer(&finding, Answer::Accept, &mut pc, now));
    assert_eq!(tips.just_changed(&pc), Some(finding.change));
    let saved = serde_json::to_string(&tips).unwrap();
    tips.close();
    assert_eq!(tips.just_changed(&pc), None);
    assert!(tips.undoable(&pc).is_some(), "still being checked");
    // Not closed, it is there again after the next start.
    assert!(Tips::read(&saved).just_changed(&pc).is_some());
}

#[test]
fn undo_puts_back_the_value_the_pc_had() {
    let mut pc = host("a");
    write(&mut pc, "bitrate_kbps", Some(Value::from(20_000)));
    write(&mut pc, "hdr", Some(Value::from(false)));
    let before = pc.settings.clone();
    let (mut tips, mut pc, finding, now) = with_tip(pc);
    assert!(tips.answer(&finding, Answer::Accept, &mut pc, now));
    assert!(tips.undo(&mut pc, now));
    assert_eq!(pc.settings, before);
}

#[test]
fn undo_never_overwrites_a_newer_change() {
    let (mut tips, mut pc, finding, now) = with_tip(host("a"));
    assert!(tips.answer(&finding, Answer::Accept, &mut pc, now));
    write(&mut pc, "bitrate_kbps", Some(Value::from(55_000)));
    assert!(tips.undoable(&pc).is_none());
    assert!(!tips.undo(&mut pc, now));
    assert_eq!(bitrate(&pc), Some(&Value::from(55_000)));
}

#[test]
fn a_refused_or_outdated_answer_changes_no_setting() {
    let (mut tips, mut pc, finding, now) = with_tip(host("a"));
    let mut other = host("b");
    assert!(
        !tips.answer(&finding, Answer::Accept, &mut other, now),
        "another PC"
    );
    assert_eq!(other.settings, None);
    assert!(!tips.answer(&finding, Answer::Dismiss, &mut pc, now));
    assert_eq!(pc.settings, None);
    assert!(
        !tips.answer(&finding, Answer::Accept, &mut pc, now),
        "answered already"
    );
    assert_eq!(pc.settings, None);
}

#[test]
fn a_missed_promise_goes_back_to_exactly_what_was() {
    let (mut tips, mut pc, finding, now) = with_tip(host("a"));
    assert!(tips.answer(&finding, Answer::Accept, &mut pc, now));
    for day in 4..8 {
        play(&mut tips, &pc, day, 60);
    }
    let now = START + 7 * DAY;
    let missed = tips
        .show(&offered(&pc), now)
        .expect("the promise was not kept");
    assert!(missed.missed);
    assert!(tips.answer(&missed, Answer::Accept, &mut pc, now));
    assert_eq!(pc.settings, None);
    assert_eq!(tips.peek(&offered(&pc), now + 10 * DAY), None);
}

#[test]
fn a_kept_promise_leaves_nothing_to_undo() {
    let (mut tips, mut pc, finding, now) = with_tip(host("a"));
    assert!(tips.answer(&finding, Answer::Accept, &mut pc, now));
    for day in 4..8 {
        play(&mut tips, &pc, day, 0);
    }
    assert!(tips.undoable(&pc).is_none());
    assert_eq!(tips.changed, None);
}

#[test]
fn a_change_by_hand_silences_the_tip_until_the_next_stream() {
    let (tips, mut pc, _, now) = with_tip(host("a"));
    write(&mut pc, "codec", Some(Value::from("H264")));
    assert_eq!(tips.peek(&offered(&pc), now), None);
}

#[test]
fn the_file_holds_no_name_and_no_address() {
    let (tips, ..) = with_tip(host("0123-the-pc"));
    let text = serde_json::to_string(&tips).unwrap();
    for private in ["Den PC", "0123-the-pc", "192.0.2", "Home"] {
        assert!(!text.contains(private), "{private}");
    }
    assert_eq!(Tips::read(&text), tips);
    assert_eq!(Tips::read("{"), Tips::default());
}

#[test]
fn one_network_has_one_mark() {
    let mark = |address: &str| network_mark(&wifi(), address);
    assert_eq!(mark("192.0.2.10"), mark("192.0.2.77"));
    assert_ne!(mark("192.0.2.10"), mark("198.51.100.10"));
    assert_eq!(mark("[2001:db8::1]"), mark("2001:db8::2"));
    assert_ne!(mark("pc.example"), mark("other.example"));
    let wired = Network {
        link_mbps: 1000,
        ..Network::default()
    };
    assert_ne!(mark("192.0.2.10"), network_mark(&wired, "192.0.2.10"));
    let hotspot = Network {
        metered: true,
        ..wifi()
    };
    assert_eq!(link(&hotspot), Link::Metered);
}

#[test]
fn every_change_has_its_setting() {
    let value = |change| target(change).map(|(key, value)| (key, value.to_string()));
    let some = |key, value: &str| Some((key, value.to_owned()));
    let codec = |to| Change::Codec {
        from: Codec::Av1,
        to,
    };
    assert_eq!(value(codec(Codec::Hevc)), some("codec", "\"Hevc\""));
    assert_eq!(value(codec(Codec::Unknown)), None);
    let rate = Change::FrameRate { from: 120, to: 90 };
    assert_eq!(value(rate), some("fps", "90"));
    let pacing = Change::Pacing {
        from: Pacing::Smoothest,
        to: Pacing::Latency,
    };
    assert_eq!(value(pacing), some("frame_pacing", "\"Latency\""));
    let hdr = Change::Hdr {
        from: true,
        to: false,
    };
    assert_eq!(value(hdr), some("hdr", "false"));
}
