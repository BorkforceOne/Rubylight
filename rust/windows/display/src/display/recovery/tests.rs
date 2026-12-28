use super::super::monitor;
use super::*;
#[test]
fn golden_restore_requires_all_active_saved_displays_but_not_inactive_ones() {
    let document = serde_json::json!({"topology":[["a"],["b"]],"primary":"a",
        "modes":{"a":{"w":1920,"h":1080,"num":60,"den":1},"b":{"w":1920,"h":1080,"num":60,"den":1}}});
    let mut snapshot = Snapshot::decode(&document).unwrap();
    assert!(snapshot.displays_present(&[monitor("a", 1, false), monitor("b", 2, false)]));
    assert!(!snapshot.displays_present(&[monitor("a", 1, false)]));
    assert!(!snapshot.displays_present(&[]));
    snapshot.nodes[1].active = false;
    assert!(snapshot.displays_present(&[monitor("a", 1, false)]));
    snapshot.nodes[0].active = false;
    assert!(!snapshot.displays_present(&[monitor("a", 1, false)]));
}
#[test]
fn a_layout_with_no_connected_display_left_has_nothing_to_turn_on() {
    // A headless host: its only display was the virtual one, gone after a crash.
    let document = serde_json::json!({"topology":[["virtual"]],"primary":"virtual",
        "modes":{"virtual":{"w":1920,"h":1080,"num":60,"den":1}}});
    let snapshot = Snapshot::decode(&document).unwrap();
    assert!(snapshot.active_ids(&[], &[], &[]).is_empty());
    assert!(
        snapshot
            .active_ids(&[], &[monitor("physical", 1, false)], &[])
            .is_empty()
    );
    // While it lives, the saved display or an excluded active one is turned on.
    let virtual_display = monitor("virtual", 1, false);
    assert_eq!(
        snapshot.active_ids(&[], std::slice::from_ref(&virtual_display), &[]),
        ["virtual"]
    );
    assert_eq!(
        snapshot.active_ids(
            std::slice::from_ref(&virtual_display),
            std::slice::from_ref(&virtual_display),
            &["VIRTUAL".into()]
        ),
        ["virtual"]
    );
}
#[test]
fn only_a_displays_sole_stream_changes_its_mode_or_hdr() {
    let (current, requested) = ((3840, 2160, 60000), (1920, 1080, 120000));
    assert_eq!(plan(1, None, &current, &requested), Plan::Change);
    assert_eq!(plan(1, None, &current, &current), Plan::Keep);
    // The first stream needed no change: the second keeps its mode.
    assert_eq!(plan(2, None, &current, &requested), Plan::Keep);
    assert_eq!(plan(2, Some(&current), &current, &requested), Plan::Keep);
    assert_eq!(plan(2, None, &false, &true), Plan::Keep);
    assert_eq!(plan(1, None, &false, &true), Plan::Change);
}
#[test]
fn a_mode_the_layout_recalled_gives_way_to_the_first_streams() {
    // Switching the other monitors off gave a 4K stream's display the size an
    // earlier stream had left it in.
    let (tv, tablet) = ((3840, 2160, 60000), (2420, 1668, 60000));
    assert_eq!(recalled(Some(tv), None, tablet), Some(tv));
    assert_eq!(recalled(Some(tv), None, (3840, 2160, 30000)), Some(tv));
    assert_eq!(recalled(Some(tv), None, tv), None);
    // The display's own timing for that rate is the stream's mode.
    assert_eq!(recalled(Some(tv), None, (3840, 2160, 59997)), None);
    // Without a requested mode the display keeps what it shows.
    assert_eq!(recalled(None, None, tablet), None);
    // Recorded before the display was turned a quarter.
    let turned = Some((1, 2));
    assert_eq!(recalled(Some(tv), turned, (2160, 3840, 60000)), None);
    assert_eq!(
        recalled(Some(tv), turned, (1668, 2420, 60000)),
        Some((2160, 3840, 60000))
    );
}
#[test]
fn a_pending_original_comes_back_rather_than_being_cleared() -> Result<()> {
    // A stream turned the TV's HDR on and ended while it was in standby:
    // the journal kept the entry and the TV came back with HDR on.
    let directory = tempfile::tempdir()?;
    let journal = directory.path().join("display-recovery.json");
    std::fs::write(
        &journal,
        serde_json::to_vec(&serde_json::json!({
            "pid": 0,
            "started": 0,
            "entries": {"tv": {"output": r"\\.\DISPLAY1", "hdr": [false, true]}},
        }))?,
    )?;
    let pending = crate::display_recovery::pending_in(&journal, "tv")?;
    // The next stream wants HDR too, so it changes nothing.
    let mut settings = Settings {
        users: 1,
        ..Default::default()
    };
    let unchanged = |_: &Monitor, _| -> Result<()> { panic!("HDR is already on") };
    lease_hdr(
        &mut settings,
        &monitor("tv", 1, true),
        Some(true),
        leftovers(&pending, true).hdr,
        |_, _| panic!("nothing to journal"),
        unchanged,
    )?;
    let no_mode = |_, _| -> Result<()> { panic!("no mode recorded") };
    let no_turn = |_, _| -> Result<()> { panic!("no rotation recorded") };
    let no_scale = |_, _| -> Result<()> { panic!("no scale recorded") };
    // Away again at its end: the entry stays for recovery.
    assert!(!restore_settings(
        &settings,
        "tv",
        "TV",
        false,
        Some(&[]),
        unchanged,
        no_mode,
        no_turn,
        no_scale
    ));
    assert_eq!(
        crate::display_recovery::pending_in(&journal, "tv")?,
        pending
    );
    // Present: the original comes back, then the entry is released.
    let mut restored = None;
    assert!(restore_settings(
        &settings,
        "tv",
        "TV",
        false,
        Some(&[monitor("tv", 2, true)]),
        |_, enabled| {
            restored = Some(enabled);
            Ok(())
        },
        no_mode,
        no_turn,
        no_scale
    ));
    assert_eq!(restored, Some(false));
    crate::display_recovery::release_in(&journal, "tv")?;
    assert_eq!(
        crate::display_recovery::pending_in(&journal, "tv")?,
        Default::default()
    );
    // Without a pending entry a stream that changes nothing records nothing.
    let mut settings = Settings {
        users: 1,
        ..Default::default()
    };
    lease_hdr(
        &mut settings,
        &monitor("tv", 1, true),
        Some(true),
        None,
        |_, _| panic!("nothing to journal"),
        unchanged,
    )?;
    assert!(settings.color.is_none());
    Ok(())
}
#[test]
fn a_stream_that_changes_a_setting_restores_the_pending_original() -> Result<()> {
    // The TV was left in HDR; this stream wants SDR.
    let mut settings = Settings {
        users: 1,
        ..Default::default()
    };
    let mut journaled = None;
    let mut set = None;
    lease_hdr(
        &mut settings,
        &monitor("tv", 1, true),
        Some(false),
        Some((false, true)),
        |before, applied| {
            journaled = Some((before, applied));
            Ok(())
        },
        |_, enabled| {
            set = Some(enabled);
            Ok(())
        },
    )?;
    assert_eq!((journaled, set), (Some((true, false)), Some(false)));
    let (_, previous, applied) = settings.color.unwrap();
    assert_eq!((previous, applied), (false, false));
    Ok(())
}
/// [`still_left`] of a display with only an HDR entry.
fn leftovers(found: &Pending, hdr: bool) -> Pending {
    still_left(
        found,
        hdr,
        || panic!("no mode recorded"),
        || panic!("no rotation recorded"),
        || panic!("no scale recorded"),
    )
}
#[test]
fn what_somebody_changed_since_an_earlier_stream_is_theirs() {
    let (desk, stream) = ((2560, 1440, 60000), (1920, 1080, 120000));
    let found = Pending {
        hdr: Some((false, true)),
        mode: Some((desk, stream)),
        rotation: Some((1, 2)),
        scale: Some((100, 125)),
        ..Default::default()
    };
    let on_return = |hdr, mode, rotation, scale| {
        still_left(&found, hdr, || Ok(mode), || Ok(rotation), || Ok(scale))
    };
    // As the stream left them, the mode in the shape the display has since it turned.
    assert_eq!(on_return(true, (1080, 1920, 120000), 2, 125), found);
    // 150 % and 270° were set by hand, HDR turned off and another resolution chosen.
    assert_eq!(
        on_return(false, (3840, 2160, 60000), 4, 150),
        Pending::default()
    );
    // Each on its own.
    let left = on_return(true, (1080, 1920, 120000), 2, 150);
    assert_eq!(
        left,
        Pending {
            scale: None,
            ..found.clone()
        }
    );
    // Not readable for the moment: the end of the stream compares it again.
    let busy = || bail!("busy");
    let unread = still_left(&found, true, || bail!("busy"), busy, busy);
    assert_eq!(unread, found);
    // An entry that names no change has nothing to put back.
    let none = Pending {
        hdr: Some((false, false)),
        ..Default::default()
    };
    assert_eq!(leftovers(&none, true), Pending::default());
    assert_eq!(leftovers(&none, false), Pending::default());
    // Cut off inside the apply, Windows may have landed on a scale of its own.
    let cut_off = Pending {
        scale: Some((100, 225)),
        scale_requested: true,
        ..Default::default()
    };
    let left = still_left(
        &cut_off,
        false,
        || panic!("no mode recorded"),
        || panic!("no rotation recorded"),
        || Ok(200),
    );
    assert_eq!(left.scale, Some((100, 200)));
}
#[test]
fn a_mode_is_recorded_in_the_shape_from_before_the_turn() {
    let portrait = (1080, 1920, 60000);
    for (turn, recorded) in [
        (None, portrait),
        (Some((1, 2)), (1920, 1080, 60000)),
        (Some((4, 1)), (1920, 1080, 60000)),
        (Some((1, 3)), portrait),
    ] {
        assert_eq!(before_turn(portrait, turn), recorded, "{turn:?}");
    }
}

fn replay_legacy_mode(fail_first_read: bool) -> Result<()> {
    use crate::display_recovery::{pending_in, replay_turned_mode};
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("display-recovery.json");
    let modes = ((1920, 1080, 60000), (2560, 1440, 60000));
    std::fs::write(
        &path,
        serde_json::to_vec(&serde_json::json!({
            "pid": 0, "started": 0,
            "entries": {"tv": {"output": "TV", "rotation": [1, 2], "mode_rate": modes}}
        }))?,
    )?;
    if fail_first_read {
        assert!(replay_turned_mode(&path, 4, |_, _, _| bail!("TV asleep")).is_err());
        let pending = pending_in(&path, "tv")?;
        assert_eq!(pending.rotation, None);
        assert_eq!(pending.mode_rotation, Some(1));
        assert_eq!(pending.mode, Some(modes));
    }
    let mut target = None;
    replay_turned_mode(&path, 4, |original, applied, reference| {
        let now = (reference.zip(Some(4)), (1440, 2560, 60000));
        target = restore_target(now, original, applied, false, None);
        Ok(())
    })?;
    assert_eq!(target, Some((1080, 1920, 60000)));
    assert_eq!(pending_in(&path, "tv")?, Pending::default());
    Ok(())
}

#[test]
fn startup_restores_a_legacy_mode_in_the_users_orientation() -> Result<()> {
    replay_legacy_mode(false)
}

#[test]
fn startup_keeps_the_legacy_mode_reference_until_a_failed_read_can_retry() -> Result<()> {
    replay_legacy_mode(true)
}

/// HDR is switched on in Windows, and a fullscreen SDR game holds it back.
fn held_back(id: &str) -> Monitor {
    let mut display = monitor(id, 1, false);
    display.hdr_requested = true;
    display
}
#[test]
fn hdr_a_fullscreen_game_holds_back_stays_the_persons() {
    for taken in [true, false] {
        let set = |_: &Monitor, enabled: bool| -> Result<()> {
            assert!(enabled);
            if taken { Ok(()) } else { bail!("timed out") }
        };
        // Nothing journaled, so there is nothing to replay after a crash either.
        let no_journal = |_, _| -> Result<()> { panic!("not the stream's change") };
        let mut at_start = Settings {
            users: 1,
            ..Default::default()
        };
        let started = lease_hdr(
            &mut at_start,
            &held_back("tv"),
            Some(true),
            None,
            no_journal,
            set,
        );
        assert_eq!(started.unwrap(), taken);
        let mut live = Settings {
            users: 1,
            ..Default::default()
        };
        let switched = switch_hdr(&mut live, &held_back("tv"), Some(true), no_journal, set);
        assert_eq!(switched.is_ok(), taken);
        for settings in [at_start, live] {
            for now in [held_back("tv"), monitor("tv", 1, true)] {
                assert!(restore_settings(
                    &settings,
                    "tv",
                    "TV",
                    false,
                    Some(&[now]),
                    |_, _| panic!("the person's HDR was changed"),
                    |_, _| panic!("no mode recorded"),
                    |_, _| panic!("no rotation recorded"),
                    |_, _| panic!("no scale recorded"),
                ));
            }
        }
    }
    // A stream that wants SDR turns it off, and its end back on.
    let mut settings = Settings {
        users: 1,
        ..Default::default()
    };
    let shown = monitor("tv", 1, true);
    lease_hdr(
        &mut settings,
        &shown,
        Some(false),
        None,
        |_, _| Ok(()),
        |_, _| Ok(()),
    )
    .unwrap();
    let (_, previous, applied) = settings.color.unwrap();
    assert_eq!((previous, applied), (true, false));
}
#[test]
fn an_earlier_streams_hdr_is_taken_back_although_a_fullscreen_game_holds_it_back() {
    let found = Pending {
        hdr: Some((false, true)),
        ..Default::default()
    };
    for requested in [None, Some(false), Some(true)] {
        let mut settings = Settings {
            users: 1,
            ..Default::default()
        };
        let display = held_back("tv");
        let left = leftovers(&found, hdr_switch(&display));
        lease_hdr(
            &mut settings,
            &display,
            requested,
            left.hdr,
            |_, _| Ok(()),
            |_, _| Ok(()),
        )
        .unwrap();
        let (_, previous, applied) = settings.color.expect("the earlier stream's change");
        assert_eq!((previous, applied), (false, true), "{requested:?}");
    }
}
#[test]
fn a_saved_layout_keeps_hdr_a_fullscreen_game_holds_back() {
    let displays = [
        held_back("tv"),
        monitor("desk", 1, false),
        monitor("side", 1, true),
    ];
    let saved = snapshot::hdr_switches(&displays);
    assert_eq!(
        (saved["tv"], saved["desk"], saved["side"]),
        (true, false, true)
    );
}
/// The launch failed with "HDR transition timed out" instead of streaming in SDR.
#[test]
fn a_stream_starts_without_the_hdr_windows_refused_and_teardown_takes_the_request_back() {
    let mut settings = Settings {
        users: 1,
        ..Default::default()
    };
    let mut journaled = None;
    let taken = lease_hdr(
        &mut settings,
        &monitor("ours", 1, false),
        Some(true),
        None,
        |before, applied| {
            journaled = Some((before, applied));
            Ok(())
        },
        |_, _| anyhow::bail!("HDR transition timed out"),
    );
    assert!(
        !taken.unwrap(),
        "refused, and no reason to refuse the stream"
    );
    assert_eq!(journaled, Some((false, true)));
    // Windows still has the request: it goes with the stream.
    let mut armed = monitor("ours", 1, false);
    armed.hdr_requested = true;
    let nothing = |_, _| -> Result<()> { panic!("only HDR was asked for") };
    let mut restored = None;
    assert!(restore_settings(
        &settings,
        "ours",
        "OURS",
        true,
        Some(&[armed]),
        |_, enabled| {
            restored = Some(enabled);
            Ok(())
        },
        |_, _| panic!("only HDR was asked for"),
        nothing,
        nothing
    ));
    assert_eq!(restored, Some(false));
}
/// Issue #208: RTX HDR switched on and off again while the stream runs.
#[test]
fn a_running_stream_switches_hdr_and_teardown_still_restores_the_state_before_it() {
    let mut settings = Settings {
        users: 1,
        ..Default::default()
    };
    // The PC's display was in SDR and the stream turned its HDR on.
    settings.color = Some((monitor("tv", 1, false), false, true));
    let color = |settings: &Settings| {
        let (_, previous, applied) = settings.color.as_ref().unwrap();
        (*previous, *applied)
    };
    let journal = std::cell::RefCell::new(vec![]);
    let record = |before, applied| {
        journal.borrow_mut().push((before, applied));
        Ok(())
    };
    let set = std::cell::Cell::new(None);
    let apply = |_: &Monitor, enabled| {
        set.set(Some(enabled));
        Ok(())
    };
    let hdr = monitor("tv", 1, true);
    assert!(switch_hdr(&mut settings, &hdr, Some(false), record, apply).unwrap());
    assert_eq!(
        (set.take(), color(&settings)),
        (Some(false), (false, false))
    );
    let sdr = monitor("tv", 1, false);
    assert!(switch_hdr(&mut settings, &sdr, Some(true), record, apply).unwrap());
    assert_eq!((set.take(), color(&settings)), (Some(true), (false, true)));
    assert_eq!(*journal.borrow(), [(true, false), (false, true)]);
    // No state asked for: the one from before the stream comes back.
    assert!(switch_hdr(&mut settings, &hdr, None, record, apply).unwrap());
    assert_eq!(
        (set.take(), color(&settings)),
        (Some(false), (false, false))
    );

    // A display another stream uses, or one without HDR, keeps its state.
    let untouched = |_: &Monitor, _| -> Result<()> { panic!("the display is left alone") };
    settings.users = 2;
    assert!(!switch_hdr(&mut settings, &sdr, Some(true), record, untouched).unwrap());
    settings.users = 1;
    let mut plain = monitor("tv", 1, false);
    plain.hdr_supported = false;
    assert!(!switch_hdr(&mut settings, &plain, Some(true), record, untouched).unwrap());
    assert_eq!(color(&settings), (false, false));

    // Windows refused: the display has the state it had, and teardown looks for that one.
    journal.borrow_mut().clear();
    let refused = |_: &Monitor, _| -> Result<()> { bail!("refused") };
    assert!(switch_hdr(&mut settings, &sdr, Some(true), record, refused).is_err());
    assert_eq!(color(&settings), (false, false));
    assert_eq!(*journal.borrow(), [(false, true), (false, false)]);
}
#[test]
fn a_refused_hdr_change_keeps_the_earlier_streams_original() -> Result<()> {
    let mut settings = Settings {
        users: 1,
        ..Default::default()
    };
    let mut journal = Vec::new();
    let taken = lease_hdr(
        &mut settings,
        &monitor("tv", 1, true),
        Some(false),
        Some((false, true)),
        |before, applied| {
            journal.push((before, applied));
            Ok(())
        },
        |_, _| anyhow::bail!("refused"),
    )?;
    assert!(!taken);
    assert_eq!(journal, vec![(true, false), (true, true)]);
    let (_, previous, applied) = settings.color.clone().unwrap();
    assert_eq!((previous, applied), (false, true));
    let mut restored = None;
    assert!(restore_settings(
        &settings,
        "tv",
        "TV",
        false,
        Some(&[monitor("tv", 2, true)]),
        |_, enabled| {
            restored = Some(enabled);
            Ok(())
        },
        |_, _| panic!("no mode recorded"),
        |_, _| panic!("no rotation recorded"),
        |_, _| panic!("no scale recorded"),
    ));
    assert_eq!(restored, Some(false));
    Ok(())
}
#[test]
fn a_refused_later_turn_keeps_the_original_and_records_what_stayed_on() -> Result<()> {
    let mut slot = Some((1, 2));
    let mut journal = Vec::new();
    let failed = lease_setting(
        1,
        &mut slot,
        2,
        3,
        |before, applied| {
            journal.push((before, applied));
            Ok(())
        },
        |_| anyhow::bail!("refused"),
    );
    assert!(failed.is_err());
    assert_eq!(slot, Some((1, 2)));
    assert_eq!(journal, vec![(2, 3), (2, 2)]);
    // A later scale over an earlier stream's pending one behaves the same.
    let mut slot = Some((100, 125));
    let mut journal = Vec::new();
    let failed = lease_setting(
        1,
        &mut slot,
        125,
        150,
        |before, applied| {
            journal.push((before, applied));
            Ok(())
        },
        |_| anyhow::bail!("refused"),
    );
    assert!(failed.is_err());
    assert_eq!(slot, Some((100, 125)));
    assert_eq!(journal, vec![(125, 150), (125, 125)]);
    Ok(())
}
#[test]
fn a_displays_sole_stream_turns_and_scales_it_and_teardown_turns_it_back_first() -> Result<()> {
    let mut settings = Settings {
        users: 1,
        ..Default::default()
    };
    let mut journaled = Vec::new();
    let mut set = Vec::new();
    // Upright (1) to 90° (2), recorded before it turns.
    assert!(lease_setting(
        settings.users,
        &mut settings.rotation,
        1,
        2,
        |before, applied| {
            journaled.push((before, applied));
            Ok(())
        },
        |rotation| {
            set.push(rotation);
            Ok(())
        },
    )?);
    assert!(lease_setting(
        settings.users,
        &mut settings.scale,
        100,
        150,
        |before, applied| {
            journaled.push((before, applied));
            Ok(())
        },
        |_| Ok(()),
    )?);
    assert_eq!((journaled, set), (vec![(1, 2), (100, 150)], vec![2]));
    assert_eq!(
        (settings.rotation, settings.scale),
        (Some((1, 2)), Some((100, 150)))
    );
    // Already at the angle, or a second stream: nothing changes.
    let mut kept = None;
    let nothing = |_, _| -> Result<()> { panic!("nothing to journal") };
    assert!(!lease_setting(1, &mut kept, 2, 2, nothing, |_| panic!(
        "not set"
    ))?);
    assert!(!lease_setting(2, &mut kept, 1, 2, nothing, |_| panic!(
        "not set"
    ))?);
    assert_eq!(kept, None);
    // An original an earlier stream left pending wins over the current value.
    let mut adopted = Some((1, 4));
    assert!(lease_setting(
        1,
        &mut adopted,
        4,
        2,
        |_, _| Ok(()),
        |_| Ok(())
    )?);
    assert_eq!(adopted, Some((1, 2)));
    // A refused turn keeps the record: teardown finds the display unturned
    // and leaves it, and recovery has the original until then.
    let mut refused = None;
    assert!(lease_setting(1, &mut refused, 1, 2, |_, _| Ok(()), |_| bail!("busy")).is_err());
    assert_eq!(refused, Some((1, 2)));
    settings.mode = Some(((2560, 1440, 60000), (2400, 1080, 120000)));
    let order = std::cell::RefCell::new(Vec::new());
    let present = [monitor("tv", 1, false)];
    assert!(restore_settings(
        &settings,
        "tv",
        "TV",
        false,
        Some(&present),
        |_, _| panic!("HDR untouched"),
        |previous, _| {
            order
                .borrow_mut()
                .push(format!("mode {}x{}", previous.0, previous.1));
            Ok(())
        },
        |previous, _| {
            order.borrow_mut().push(format!("rotation {previous}"));
            Ok(())
        },
        |previous, _| {
            order.borrow_mut().push(format!("scale {previous}"));
            Ok(())
        },
    ));
    // The mode was recorded in the shape the display had before it turned.
    assert_eq!(order.take(), ["rotation 1", "mode 2560x1440", "scale 100"]);
    // Gone at the end: nothing is turned, scaled, or re-moded and the journal entry stays.
    assert!(!restore_settings(
        &settings,
        "tv",
        "TV",
        false,
        Some(&[]),
        |_, _| panic!("HDR untouched"),
        |_, _| panic!("a display that is gone must not restore mode"),
        |_, _| panic!("a display that is gone is not turned"),
        |_, _| panic!("a display that is gone is not scaled"),
    ));
    // A failed mode read/restore keeps the journal entry for recovery too.
    assert!(!restore_settings(
        &settings,
        "tv",
        "TV",
        false,
        Some(&present),
        |_, _| panic!("HDR untouched"),
        |_, _| bail!("mode query failed"),
        |_, _| Ok(()),
        |_, _| Ok(()),
    ));
    // A failed turn back keeps the entry for recovery too.
    assert!(!restore_settings(
        &settings,
        "tv",
        "TV",
        false,
        Some(&present),
        |_, _| panic!("HDR untouched"),
        |_, _| Ok(()),
        |_, _| bail!("busy"),
        |_, _| Ok(()),
    ));
    Ok(())
}
#[test]
fn a_physical_stream_takes_the_named_display_or_the_primary_one() {
    let mut first = monitor("a", 1, false);
    first.monitor_device_path = r"\\?\DISPLAY#A".into();
    let mut primary = monitor("b", 2, false);
    primary.primary = true;
    primary.display_name = r"\\.\DISPLAY2".into();
    primary.monitor_device_path = r"\\?\DISPLAY#B".into();
    let choices = [first, primary];
    assert_eq!(
        choose(&choices, "a").map(|m| m.device_id.as_str()),
        Some("a")
    );
    assert_eq!(
        choose(&choices, "").map(|m| m.device_id.as_str()),
        Some("b")
    );
    assert!(choose(&choices, "missing").is_none());
    assert_eq!(
        choose(&choices[..1], "").map(|m| m.device_id.as_str()),
        Some("a")
    );
}
#[test]
fn previous_golden_snapshot_import_preserves_fractional_rates_clones_hdr_and_origins() {
    let document = serde_json::json!({
        "topology":[["a","b"]],"primary":"a",
        "modes":{"a":{"w":1920,"h":1080,"num":60000,"den":1001},"b":{"w":1920,"h":1080,"num":60000,"den":1001}},
        "hdr":{"a":"on","b":"off"}, "origins":{"a":{"x":-1920,"y":0},"b":{"x":-1920,"y":0}},
        "layouts":{"a":{"rotation":90},"b":{"rotation":0}}
    });
    let snapshot = Snapshot::decode(&document).unwrap();
    assert!((snapshot.nodes[0].mode.refresh_hz - 59.94005994).abs() < 1e-8);
    assert_eq!(snapshot.nodes[0].desired_position.x, -1920);
    assert!(snapshot.nodes[0].primary);
    assert_eq!(
        snapshot.clone_groups,
        [vec!["a".to_owned(), "b".to_owned()]]
    );
    assert!(snapshot.hdr["a"]);
    assert!(!snapshot.hdr["b"]);
    assert_eq!(snapshot.rotation["a"], 2);
    let mut malformed = document.clone();
    malformed["modes"]["a"]["den"] = 0.into();
    assert!(Snapshot::decode(&malformed).is_err());
    assert!(Snapshot::decode(&serde_json::json!({"version":2,"nodes":[],"hdr":{}})).is_err());
}
#[test]
fn a_display_back_at_its_saved_scale_logs_nothing() {
    assert!(!scale_moved(125, Some(125), Some(125)));
    assert!(!scale_moved(125, None, None));
    assert!(!scale_moved(125, None, Some(125)));
}
#[test]
fn a_display_back_at_another_scale_is_logged_even_if_its_mode_fixes_it() {
    assert!(scale_moved(125, Some(100), Some(125)));
    assert!(scale_moved(125, Some(125), Some(150)));
    assert!(scale_moved(100, None, Some(125)));
}

#[test]
fn reapplied_timing_controls_teardown() -> Result<()> {
    let desktop = (1920, 1080, 60000);
    let stream = (3840, 2160, 60000);
    let initial = (3840, 2160, 59940);
    let tablet = (2420, 1668, 30000);
    for landed in [stream, (3840, 2160, 30000)] {
        let mut settings = Settings {
            held: Some(stream),
            ..Default::default()
        };
        let mut journal = Vec::new();
        let mut record = |original, mode, pending: Option<Timing>| {
            journal.push((original, mode, pending));
            Ok(())
        };
        let (_, applied) = apply_physical_mode(
            &mut settings,
            (None, desktop),
            stream,
            &mut record,
            || Ok(()),
            || Ok((None, initial)),
        )?;
        applied?;
        // The layout is captured after acquisition, before turning the other displays off.
        let baseline = arrangement_mode(&settings, initial, None, None);
        let wanted = recalled(settings.held, None, tablet).unwrap();
        note_recalled_mode(&mut settings, stream, tablet, None);
        let (_, applied) = apply_physical_mode(
            &mut settings,
            (None, tablet),
            wanted,
            &mut record,
            || {
                anyhow::ensure!(landed == stream, "refresh refused");
                Ok(())
            },
            || Ok((None, landed)),
        )?;
        assert_eq!(applied.is_ok(), landed == stream);
        let (previous, applied) = settings.mode.unwrap();
        assert_eq!(previous, desktop);
        let restore = |now| {
            crate::display_recovery::restore_mode_needed(
                settings.mode_requested,
                now,
                applied,
                previous,
            )
        };
        assert!(restore(landed));
        // The arrangement goes back first. Its own snapshot must not reintroduce
        // the acquisition timing, even if a partial repair changed the rate.
        let finish = |live| {
            let shown = arrangement_mode(&settings, baseline, Some((None, live)), None);
            if restore(shown) { previous } else { shown }
        };
        assert_eq!(finish(landed), desktop);
        assert_eq!(baseline, desktop);
        assert_eq!(finish(initial), initial, "a later manual choice survives");
        assert_eq!(finish(tablet), tablet);
        assert!(
            !restore(initial),
            "a skipped layout also leaves a manual choice alone"
        );
        assert_eq!(
            journal,
            [
                (desktop, stream, Some(desktop)),
                (desktop, initial, None),
                (desktop, stream, Some(tablet)),
                (desktop, landed, None)
            ]
        );
    }
    Ok(())
}

#[test]
fn nominal_layout_readback_is_owned_without_a_mode_write() -> Result<()> {
    let desktop = (1920, 1080, 60000);
    let initial = (3840, 2160, 59940);
    let stream = (3840, 2160, 60000);
    let mut settings = Settings {
        held: Some(stream),
        mode: Some((desktop, initial)),
        ..Default::default()
    };
    let baseline = arrangement_mode(&settings, initial, None, None);
    assert_eq!(recalled(settings.held, None, stream), None);
    let mut journal = None;
    observe_layout_mode(&mut settings, stream, stream, None, |old, landed| {
        journal = Some((old, landed));
        Ok(())
    })?;
    let (previous, applied) = settings.mode.unwrap();
    // Even when arrangement restoration fails or is skipped, the guard recognizes 60.
    assert!(crate::display_recovery::restore_mode_needed(
        false, stream, applied, previous
    ));
    assert_eq!(journal, Some((desktop, stream)));
    assert_eq!(
        arrangement_mode(&settings, baseline, Some((None, stream)), None),
        desktop
    );
    assert_eq!(
        arrangement_mode(&settings, baseline, Some((None, initial)), None),
        initial
    );
    observe_layout_mode(&mut settings, stream, stream, None, |_, _| {
        panic!("redundant journal write")
    })?;
    Ok(())
}

#[test]
fn failed_mode_recording_keeps_the_best_teardown_evidence() {
    let desktop = (1920, 1080, 60000);
    let initial = (3840, 2160, 59940);
    let stream = (3840, 2160, 60000);
    let mut settings = Settings {
        held: Some(stream),
        mode: Some((desktop, initial)),
        ..Default::default()
    };
    let refused = || anyhow::anyhow!("journal unavailable");
    assert!(
        apply_physical_mode(
            &mut settings,
            (None, initial),
            stream,
            |_, _, _| Err(refused()),
            || panic!("write without journal"),
            || unreachable!()
        )
        .is_err()
    );
    assert_eq!(settings.mode, Some((desktop, initial)));
    assert!(
        apply_physical_mode(
            &mut settings,
            (None, initial),
            stream,
            |_, _, _| Ok(()),
            || Ok(()),
            || Err(anyhow::anyhow!("display gone"))
        )
        .is_err()
    );
    assert!(settings.mode_requested);
    assert_eq!(settings.mode, Some((desktop, stream)));
    let partial = (3840, 2160, 30000);
    assert!(
        apply_physical_mode(
            &mut settings,
            (None, initial),
            stream,
            |_, _, pending| if pending.is_some() {
                Ok(())
            } else {
                Err(refused())
            },
            || Err(anyhow::anyhow!("refresh refused")),
            || Ok((None, partial))
        )
        .is_err()
    );
    assert!(!settings.mode_requested);
    assert_eq!(settings.mode, Some((desktop, partial)));
    assert!(
        observe_layout_mode(&mut settings, stream, stream, None, |_, _| Err(refused())).is_err()
    );
    assert_eq!(settings.mode, Some((desktop, stream)));
}

#[test]
fn an_unchanged_desktop_can_be_retimed_by_the_layout_alone() -> Result<()> {
    let desktop = (3840, 2160, 60000);
    let mut settings = Settings {
        held: Some(desktop),
        rotation: Some((1, 2)),
        ..Default::default()
    };
    let portrait = (2160, 3840, 60000);
    let recalled_rate = (2160, 3840, 59940);
    let turn = settings.rotation;
    let baseline = arrangement_mode(&settings, portrait, None, Some(2));
    assert_eq!(baseline, portrait);
    assert_eq!(recalled(settings.held, turn, recalled_rate), None);
    observe_layout_mode(
        &mut settings,
        desktop,
        recalled_rate,
        turn,
        |before, actual| {
            assert_eq!((before, actual), (desktop, (3840, 2160, 59940)));
            Ok(())
        },
    )?;
    assert_eq!(settings.mode, Some((desktop, (3840, 2160, 59940))));
    assert_eq!(
        arrangement_mode(&settings, baseline, Some((turn, recalled_rate)), Some(2)),
        portrait
    );
    Ok(())
}

#[test]
fn failed_repairs_keep_the_desktop_through_arrangement_and_guard_teardown() -> Result<()> {
    use crate::display_recovery::{pending_in, release_in, restore_mode_needed};
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("display-recovery.json");
    let desktop = (1920, 1080, 60000);
    let initial = (3840, 2160, 59940);
    let stream = (3840, 2160, 60000);
    let recalled = (2420, 1668, 30000);
    let partial = (3840, 2160, 30000);
    for turn in [None, Some((1, 2))] {
        let shown = |mode| before_turn(mode, turn);
        let rotation = turn.map(|(_, current)| current);
        for refused_journal in [true, false] {
            let mut settings = Settings {
                held: Some(stream),
                mode: Some((desktop, initial)),
                rotation: turn,
                ..Default::default()
            };
            let baseline = arrangement_mode(&settings, shown(initial), None, rotation);
            let write = |target: Timing, from: Option<Timing>| -> Result<()> {
                std::fs::write(
                    &path,
                    serde_json::to_vec(&serde_json::json!({
                        "pid": 0, "started": 0, "entries": {"tv": {
                            "output":"TV", "mode_rate":[desktop, target],
                            "mode_rate_requested":from.is_some(), "mode_from":from,
                            "rotation":turn
                        }}
                    }))?,
                )?;
                Ok(())
            };
            write(initial, None)?;
            note_recalled_mode(&mut settings, stream, shown(recalled), turn);
            assert!(
                apply_physical_mode(
                    &mut settings,
                    (turn, shown(recalled)),
                    shown(stream),
                    |previous, wanted, from| {
                        assert_eq!((previous, wanted, from), (desktop, stream, Some(recalled)));
                        anyhow::ensure!(!refused_journal, "journal refused");
                        write(wanted, from)
                    },
                    || {
                        assert!(!refused_journal);
                        anyhow::bail!("rate refused")
                    },
                    || anyhow::bail!("readback unavailable"),
                )
                .is_err()
            );
            let landed = if refused_journal { recalled } else { partial };
            let pending = pending_in(&path, "tv")?;
            if !refused_journal {
                assert_eq!(pending.mode_from, Some(recalled));
                let adopted = still_left(
                    &pending,
                    false,
                    || Ok(shown(landed)),
                    || Ok(rotation.unwrap_or(1)),
                    || unreachable!(),
                );
                assert_eq!(adopted.mode, Some((desktop, stream)));
            }
            let end =
                |live| arrangement_mode(&settings, baseline, Some((turn, shown(live))), rotation);
            assert_eq!(end(landed), shown(desktop));
            assert_eq!(end(initial), shown(initial), "later manual 59.94 Hz");
            // If arrangement replay failed, an absent TV keeps its entry. A
            // successful retry turns it back before comparing the actual timing.
            let mut current = shown(landed);
            let mut finish = |present: &[Monitor]| {
                let mode = std::cell::Cell::new(current);
                let ok = restore_settings(
                    &settings,
                    "tv",
                    "TV",
                    false,
                    Some(present),
                    |_, _| unreachable!(),
                    |previous, applied| {
                        if restore_mode_needed(
                            settings.mode_requested,
                            mode.get(),
                            applied,
                            settings.mode_from.unwrap_or(previous),
                        ) {
                            mode.set(previous);
                        }
                        Ok(())
                    },
                    |_, _| {
                        mode.set(shown(mode.get()));
                        Ok(())
                    },
                    |_, _| unreachable!(),
                );
                current = mode.get();
                finish_journal(
                    &settings,
                    ok,
                    || release_in(&path, "tv"),
                    |before, actual| {
                        assert_eq!(before, desktop);
                        write(actual, None)
                    },
                )?;
                Ok::<_, anyhow::Error>(ok)
            };
            assert!(!finish(&[])?);
            let retry = pending_in(&path, "tv")?;
            if refused_journal {
                assert_eq!(retry.mode, Some((desktop, recalled)));
            } else {
                assert_eq!(retry, pending);
            }
            assert!(
                still_left(
                    &retry,
                    false,
                    || Ok(shown(landed)),
                    || Ok(rotation.unwrap_or(1)),
                    || unreachable!()
                )
                .mode
                .is_some()
            );
            assert!(finish(&[monitor("tv", 2, false)])?);
            assert_eq!(current, desktop);
            assert_eq!(pending_in(&path, "tv")?, Pending::default());
        }
    }
    Ok(())
}

#[test]
fn layout_failures_preserve_the_first_error_and_restore_only_owned_timings() -> Result<()> {
    use crate::display_recovery::restore_mode_needed;
    use std::cell::Cell;
    let desktop = (1920, 1080, 60000);
    let initial = (3840, 2160, 59940);
    let stream = (3840, 2160, 60000);
    let manual = (2560, 1440, 120000);
    let recall = (2420, 1668, 30000);
    // Each number is the count of successful Windows writes before failure.
    for (writes, failure) in [(0, "activation"), (1, "query"), (1, "positions"), (2, "")] {
        for fault in [
            "none", "rotation", "timing", "offline", "journal", "set", "readback", "record",
        ] {
            let turn = Some((1, 2));
            let shown = |m| before_turn(m, turn);
            let mut settings = Settings {
                held: Some(stream),
                mode: Some((desktop, initial)),
                rotation: turn,
                ..Default::default()
            };
            let baseline = arrangement_mode(&settings, shown(initial), None, Some(2));
            let live = Cell::new(shown(manual));
            let mut attempts = 0;
            let result = Topology::verified_layout(
                || {
                    for _ in 0..writes {
                        Topology::layout_written();
                        live.set(shown(recall));
                    }
                    anyhow::ensure!(failure.is_empty(), "{failure}");
                    Ok(())
                },
                || {
                    verify_timing(
                        &mut settings,
                        initial,
                        false,
                        || {
                            if live.get() != shown(recall) {
                                anyhow::ensure!(fault != "readback", "readback");
                                return Ok((turn, live.get()));
                            }
                            attempts += 1;
                            anyhow::ensure!(
                                fault != "offline" && !(attempts == 1 && fault == "rotation"),
                                "rotation"
                            );
                            anyhow::ensure!(attempts != 1 || fault != "timing", "timing");
                            Ok((turn, live.get()))
                        },
                        |_, _, pending| {
                            anyhow::ensure!(
                                fault
                                    != if pending.is_some() {
                                        "journal"
                                    } else {
                                        "record"
                                    },
                                "journal failed"
                            );
                            Ok(())
                        },
                        |_, wanted| {
                            live.set(if matches!(fault, "set" | "readback") {
                                shown((3840, 2160, 30000))
                            } else {
                                wanted
                            });
                            anyhow::ensure!(fault != "set", "rate refused");
                            Ok(())
                        },
                    )
                },
            );
            if !failure.is_empty() {
                assert_eq!(result.unwrap_err().to_string(), failure);
            } else {
                assert_eq!(
                    result.is_ok(),
                    matches!(fault, "none" | "rotation" | "timing")
                );
            }
            // The first successful sample after both probes failed might
            // already be a user's edit. Neither a pause nor teardown owns it.
            for edited in [false, true] {
                let mode = Cell::new(if edited { shown(manual) } else { live.get() });
                let expected = if edited || writes == 0 {
                    manual
                } else if fault == "offline" {
                    recall
                } else {
                    desktop
                };
                assert_eq!(
                    arrangement_mode(&settings, baseline, Some((turn, mode.get())), Some(2)),
                    shown(expected)
                );
                // No arrangement replay. The guard must also reach the same result.
                let restored = restore_settings(
                    &settings,
                    "tv",
                    "TV",
                    false,
                    Some(&[monitor("tv", 2, false)]),
                    |_, _| unreachable!(),
                    |original, applied| {
                        if restore_mode_needed(
                            settings.mode_requested,
                            mode.get(),
                            applied,
                            settings.mode_from.unwrap_or(original),
                        ) {
                            mode.set(original);
                        }
                        Ok(())
                    },
                    |_, _| {
                        mode.set(shown(mode.get()));
                        Ok(())
                    },
                    |_, _| unreachable!(),
                );
                assert_eq!(mode.get(), expected);
                let mut released = false;
                finish_journal(
                    &settings,
                    restored,
                    || {
                        released = true;
                        Ok(())
                    },
                    |_, _| unreachable!(),
                )?;
                assert!(released);
            }
            assert_eq!(
                attempts,
                if writes == 0 {
                    0
                } else if matches!(fault, "rotation" | "timing" | "offline") {
                    2
                } else {
                    1
                }
            );
        }
    }
    Ok(())
}

#[test]
fn layout_ownership_follows_the_display_and_its_live_rotation() -> Result<()> {
    let desktop = (1920, 1080, 60000);
    let stream = (3840, 2160, 60000);
    let manual = (2560, 1440, 120000);
    let portrait = Some((1, 2));
    let upright = Some((1, 1));
    for (before, post, end, expected) in [
        // B joins and positions displays while A stays at its user's setting.
        (manual, Ok(manual), manual, manual),
        // Both probes failed. The first readable timing is a paused user's edit.
        (stream, Err(()), manual, manual),
        // Windows turns the display back during the layout.
        (stream, Ok((2420, 1668, 30000)), stream, desktop),
        (stream, Ok(stream), stream, desktop),
    ] {
        let mut settings = Settings {
            held: Some(stream),
            mode: Some((desktop, stream)),
            rotation: portrait,
            ..Default::default()
        };
        let saved = arrangement_mode(&settings, before_turn(stream, portrait), None, Some(2));
        let writes = std::cell::Cell::new(0);
        let result = verify_timing(
            &mut settings,
            before,
            false,
            || {
                if writes.get() != 0 {
                    return Ok((portrait, before_turn(stream, portrait)));
                }
                post.map(|m| (upright, m))
                    .map_err(|_| anyhow::anyhow!("offline"))
            },
            |_, _, _| Ok(()),
            |_, wanted| {
                assert_eq!(wanted, stream);
                writes.set(writes.get() + 1);
                Ok(())
            },
        );
        assert_eq!(result.is_err(), post.is_err());
        assert_eq!(writes.get(), usize::from(post == Ok((2420, 1668, 30000))));
        assert_eq!(settings.rotation, portrait);
        for live_turn in [upright, portrait] {
            let live = before_turn(end, live_turn);
            let restored = arrangement_mode(&settings, saved, Some((live_turn, live)), Some(2));
            assert_eq!(before_turn(restored, portrait), expected);
            // Without arrangement replay the guard compares after rotation restoration.
            let mut final_mode = before_turn(live, live_turn);
            let ok = restore_settings(
                &settings,
                "tv",
                "TV",
                false,
                Some(&[monitor("tv", 2, false)]),
                |_, _| unreachable!(),
                |original, _| {
                    if owns_timing(&settings, final_mode) {
                        final_mode = original;
                    }
                    Ok(())
                },
                |start, applied| {
                    assert_eq!((start, applied), (1, 2));
                    Ok(())
                },
                |_, _| unreachable!(),
            );
            assert!(ok);
            assert_eq!(final_mode, expected);
        }
    }
    Ok(())
}

#[test]
fn manual_baselines_survive_layout_recall_without_a_rotation_lease() -> Result<()> {
    use std::cell::Cell;
    let desktop = (1920, 1080, 60000);
    let stream = (3840, 2160, 60000);
    let manual = (2560, 1440, 120000);
    for (reference, current) in [(1, 1), (1, 2), (2, 1)] {
        let turn = Some((reference, current));
        let shown = |m| before_turn(m, turn);
        for edited in [false, true] {
            for fail in ["none", "positions", "mode", "readback"] {
                let mut settings = Settings {
                    held: Some(stream),
                    mode: Some((desktop, stream)),
                    mode_rotation: Some(reference),
                    ..Default::default()
                };
                let pre = if edited { manual } else { stream };
                let mut baseline = desktop;
                adopt_manual(&mut settings, pre, || {
                    baseline = pre;
                    Ok(())
                })?;
                let live = Cell::new(shown(stream));
                let mut writes = 0;
                let mut durable = None;
                let result = Topology::verified_layout(
                    || {
                        Topology::layout_written();
                        anyhow::ensure!(fail != "positions", "positions");
                        Ok(())
                    },
                    || {
                        verify_timing(
                            &mut settings,
                            pre,
                            false,
                            || {
                                anyhow::ensure!(
                                    fail != "readback" || live.get() == shown(stream),
                                    "unreadable"
                                );
                                Ok((turn, live.get()))
                            },
                            |old, mode, from| {
                                durable = Some((old, mode, from));
                                Ok(())
                            },
                            |_, wanted| {
                                assert_eq!(wanted, shown(manual));
                                writes += 1;
                                if matches!(fail, "mode" | "readback") {
                                    live.set(shown((2560, 1440, 60000)));
                                    anyhow::bail!("rate refused");
                                }
                                live.set(wanted);
                                Ok(())
                            },
                        )
                    },
                );
                assert_eq!(
                    result.is_err(),
                    fail == "positions" || (edited && fail != "none")
                );
                assert_eq!(writes, usize::from(edited));
                assert_eq!(settings.rotation, None);
                let expected = if edited { manual } else { desktop };
                assert_eq!(
                    arrangement_mode(
                        &settings,
                        baseline,
                        Some((turn, live.get())),
                        Some(reference)
                    ),
                    expected
                );
                let (old, applied) = settings.mode.unwrap();
                assert_eq!(
                    restore_target(
                        (turn, live.get()),
                        old,
                        applied,
                        settings.mode_requested,
                        settings.mode_from
                    ),
                    Some(shown(expected))
                );
                if edited {
                    let (old, applied, from) = durable.unwrap();
                    assert_eq!(
                        restore_target((turn, live.get()), old, applied, from.is_some(), from),
                        Some(shown(manual))
                    );
                }
                assert_eq!(
                    restore_target(
                        (turn, shown((1280, 720, 60000))),
                        old,
                        applied,
                        settings.mode_requested,
                        settings.mode_from
                    ),
                    None
                );
            }
        }
    }
    Ok(())
}

#[test]
fn virtual_join_remembers_the_manual_timing_before_driver_arrival() -> Result<()> {
    use std::cell::Cell;
    let desktop = (1920, 1080, 60000);
    let stream = (3840, 2160, 60000);
    let manual = (2560, 1440, 120000);
    let mut original = Snapshot::decode(&serde_json::json!({
        "topology":[["a"]],"primary":"a","modes":{"a":{"w":1440,"h":2560,"num":120,"den":1}}
    }))?;
    original.rotation.insert("a".into(), 2);
    for failure in ["none", "creation", "positions", "mode"] {
        let mut settings = Settings {
            held: Some(stream),
            mode_rotation: Some(1),
            ..Default::default()
        };
        let mut baseline = original.clone();
        baseline.rotation.insert("a".into(), 1);
        let (_, applied) = apply_physical_mode(
            &mut settings,
            (None, desktop),
            stream,
            |_, _, _| Ok(()),
            || Ok(()),
            || Ok((None, stream)),
        )?;
        applied?;
        baseline.remember_timing("a", desktop, Some(1));
        // A user turns A and selects 1440p120 before B's driver is called.
        let (turn, raw) = original.observed_mode("a", settings.mode_rotation)?;
        let before = before_turn(raw, turn);
        let mut durable = desktop;
        adopt_manual(&mut settings, before, || {
            durable = before;
            baseline.remember_timing("a", before, Some(1));
            Ok(())
        })?;
        let live = Cell::new(stream);
        let check = |settings: &mut Settings, prior| {
            verify_timing(
                settings,
                prior,
                false,
                || Ok((Some((1, 1)), live.get())),
                |old, _, _| {
                    assert_eq!(old, manual);
                    Ok(())
                },
                |_, wanted| {
                    assert_eq!(wanted, manual);
                    anyhow::ensure!(failure != "mode", "driver refused timing");
                    live.set(wanted);
                    Ok(())
                },
            )
        };
        // Even a failed creation can commit before rollback.
        let creation = Topology::verified_layout(
            || {
                Topology::layout_written();
                live.set(stream);
                anyhow::ensure!(failure != "creation", "resolve");
                Ok(())
            },
            || check(&mut settings, before),
        );
        assert_eq!(creation.is_err(), matches!(failure, "creation" | "mode"));
        if failure != "creation" {
            let at_join = live.get();
            let joined = Topology::verified_layout(
                || {
                    Topology::layout_written();
                    anyhow::ensure!(failure != "positions", "positioning");
                    // The normal saved-layout repair puts back the pre-driver snapshot.
                    live.set(manual);
                    Ok(())
                },
                || check(&mut settings, at_join),
            );
            assert_eq!(joined.is_err(), failure == "positions");
        }
        let saved = baseline.observed_mode("a", Some(1))?.1;
        assert_eq!(saved, manual);
        assert_eq!(durable, manual);
        let restored =
            arrangement_mode(&settings, saved, Some((Some((1, 1)), live.get())), Some(1));
        assert_eq!(restored, manual);
        live.set(restored);
        assert!(restore_settings(
            &settings,
            "a",
            "A",
            false,
            Some(&[monitor("a", 1, false)]),
            |_, _| unreachable!(),
            |old, applied| {
                if let Some(target) = restore_target(
                    (None, live.get()),
                    old,
                    applied,
                    settings.mode_requested,
                    settings.mode_from,
                ) {
                    live.set(target);
                }
                Ok(())
            },
            |_, _| unreachable!(),
            |_, _| unreachable!()
        ));
        assert_eq!(live.get(), manual);
    }
    Ok(())
}

#[test]
fn final_removal_defends_manual_timing_and_reuses_creation_evidence() -> Result<()> {
    use std::cell::Cell;
    let stream = (3840, 2160, 60000);
    let manual = (2560, 1440, 120000);
    let recalled = (1920, 1080, 60000);
    for nested in [false, true] {
        let live = Cell::new(manual);
        let mut settings = Settings {
            held: Some(stream),
            ..Default::default()
        };
        let mut saved = stream;
        let repairs = Cell::new(0);
        let capture = || -> Result<_> {
            let before = live.get();
            adopt_manual(&mut settings, before, || {
                saved = before;
                Ok(())
            })?;
            let (live, repairs) = (&live, &repairs);
            Ok(Topology::verify_on_drop(move || {
                verify_timing(
                    &mut settings,
                    before,
                    false,
                    || Ok((None, live.get())),
                    |_, _, _| Ok(()),
                    |_, wanted| {
                        repairs.set(repairs.get() + 1);
                        live.set(wanted);
                        Ok(())
                    },
                )
                .unwrap();
            }))
        };
        let remove = || {
            Topology::layout_written();
            live.set(recalled);
        };
        if nested {
            let _arrival = capture()?;
            Topology::layout_written();
            live.set(stream);
            Topology::with_removal(
                || -> Result<()> { panic!("recaptured during rollback") },
                remove,
            );
        } else {
            Topology::with_removal(capture, remove);
        }
        assert_eq!(saved, manual);
        assert_eq!(live.get(), manual);
        assert_eq!(repairs.get(), 1);
    }
    Ok(())
}

#[test]
fn failed_capture_still_removes_and_does_not_suppress_the_next_guard() {
    let mut removed = false;
    Topology::with_removal(
        || -> Result<()> { anyhow::bail!("journal unavailable") },
        || removed = true,
    );
    assert!(removed);

    let mut verified = false;
    Topology::with_removal(
        || Ok(Topology::verify_on_drop(|| verified = true)),
        Topology::layout_written,
    );
    assert!(verified);
}

fn saved_layout(ids: &[&str]) -> Snapshot {
    let topology: Vec<Vec<String>> = ids.iter().map(|id| vec![(*id).to_string()]).collect();
    let modes: serde_json::Map<String, serde_json::Value> = ids
        .iter()
        .map(|id| {
            (
                (*id).to_string(),
                serde_json::json!({"w": 1920, "h": 1080, "num": 60, "den": 1}),
            )
        })
        .collect();
    Snapshot::decode(&serde_json::json!({
        "topology": topology,
        "primary": ids[0],
        "modes": modes,
    }))
    .unwrap()
}

fn listing(ids: &[&str], complete: bool) -> crate::display::RecoveryListing {
    crate::display::RecoveryListing {
        monitors: ids
            .iter()
            .enumerate()
            .map(|(i, id)| monitor(*id, i as u32 + 1, false))
            .collect(),
        complete,
    }
}

#[test]
fn an_unknown_connected_display_does_not_stop_the_saved_layout() -> Result<()> {
    let saved = saved_layout(&["a"]);
    let active = listing(&["a"], true);
    let available = crate::display::RecoveryListing {
        monitors: vec![monitor("a", 1, false), monitor("unknown", 2, false)],
        complete: false,
    };
    let mut restored = false;
    saved.restore_excluding_with(
        &[],
        &active,
        &available,
        |_| panic!("not an incomplete missing layout"),
        |_, _| panic!("must use the complete path"),
        |ids| {
            assert_eq!(ids, ["a"]);
            restored = true;
            Ok(())
        },
    )?;
    assert!(restored);
    Ok(())
}

#[test]
fn an_incomplete_list_with_a_missing_saved_display_restores_the_rest_and_reports_an_error() {
    let saved = saved_layout(&["a", "b"]);
    let active = listing(&["a"], false);
    let available = listing(&["a"], false);
    let mut applied = None;
    let error = saved
        .restore_excluding_with(
            &[],
            &active,
            &available,
            |_| false,
            |ids, activate| {
                applied = Some((ids.to_vec(), activate));
                bail!("display layout restored except b mode refused")
            },
            |_| panic!("must not take the complete path"),
        )
        .unwrap_err();
    assert_eq!(applied, Some((vec!["a".to_string()], true)));
    assert!(!crate::display::restore_was_refused(&error));
    assert!(format!("{error:#}").contains("incomplete"));
}

#[test]
fn an_incomplete_list_without_any_saved_display_is_not_nothing_to_restore() -> Result<()> {
    let saved = saved_layout(&["a"]);
    let incomplete = listing(&[], false);
    let error = saved
        .restore_excluding_with(
            &[],
            &incomplete,
            &incomplete,
            |_| panic!("no known display to compare"),
            |_, _| panic!("nothing to write"),
            |_| panic!("nothing to restore"),
        )
        .unwrap_err();
    assert!(format!("{error:#}").contains("incomplete"));

    let empty = listing(&[], true);
    saved.restore_excluding_with(
        &[],
        &empty,
        &empty,
        |_| panic!("nothing to compare"),
        |_, _| panic!("nothing to write"),
        |_| panic!("nothing to restore"),
    )?;
    Ok(())
}

#[test]
fn an_unknown_active_display_is_not_switched_off() {
    use crate::display::topology::keep_unidentified_active;
    let path = |adapter: u32, source: u32, target: u32| {
        let luid = LUID {
            LowPart: adapter,
            HighPart: 0,
        };
        let mut path = DISPLAYCONFIG_PATH_INFO::default();
        path.sourceInfo.adapterId = luid;
        path.sourceInfo.id = source;
        path.targetInfo.adapterId = luid;
        path.targetInfo.id = target;
        path.flags = DISPLAYCONFIG_PATH_ACTIVE;
        path
    };
    let known = path(0x100, 0, 10);
    let unknown = path(0x200, 1, 20);
    let extra = path(0x300, 2, 30);
    let mut identified = [
        monitor("known", 0x100, false),
        monitor("extra", 0x300, false),
    ];
    identified[0].target = 10;
    identified[1].target = 30;
    identified[1].source = 2;
    let mut chosen = vec![known];
    keep_unidentified_active(&[known, unknown, extra], &identified, &mut chosen);
    assert!(
        chosen
            .iter()
            .any(|p| p.targetInfo.adapterId == unknown.targetInfo.adapterId
                && p.targetInfo.id == unknown.targetInfo.id)
    );
    assert!(
        !chosen
            .iter()
            .any(|p| p.targetInfo.adapterId == extra.targetInfo.adapterId
                && p.targetInfo.id == extra.targetInfo.id)
    );
}

#[test]
fn unidentified_active_display_reserves_its_source_on_same_adapter() {
    use crate::display::topology::active_paths_with_unidentified;
    let luid = LUID {
        LowPart: 0x100,
        HighPart: 0,
    };
    let path = |source: u32, target: u32, active: bool| {
        let mut path = DISPLAYCONFIG_PATH_INFO::default();
        path.sourceInfo.adapterId = luid;
        path.sourceInfo.id = source;
        path.targetInfo.adapterId = luid;
        path.targetInfo.id = target;
        path.targetInfo.targetAvailable = true.into();
        path.flags = if active { DISPLAYCONFIG_PATH_ACTIVE } else { 0 };
        path
    };
    // Single-GPU PC: unidentified active display (target 20) holds source 0;
    // saved primary (target 10) prefers source 0 and also has source 1 available.
    let primary_src0 = path(0, 10, false);
    let primary_src1 = path(1, 10, false);
    let unidentified_src0 = path(0, 20, true);
    let all = [primary_src0, primary_src1, unidentified_src0];
    let candidates = [(vec![primary_src0, primary_src1], Some(0), true)];
    let chosen = active_paths_with_unidentified(&all, &[], &candidates).unwrap();
    assert_eq!(chosen.len(), 2);
    let restored = chosen.iter().find(|p| p.targetInfo.id == 10).unwrap();
    let kept = chosen.iter().find(|p| p.targetInfo.id == 20).unwrap();
    assert_eq!(restored.sourceInfo.id, 1);
    assert_eq!(kept.sourceInfo.id, 0);
}

#[test]
fn keep_unidentified_active_does_not_duplicate_target_moved_to_another_source() {
    use crate::display::topology::{active_paths_with_unidentified, keep_unidentified_active};
    let luid = LUID {
        LowPart: 0x100,
        HighPart: 0,
    };
    let path = |source: u32, target: u32, active: bool| {
        let mut path = DISPLAYCONFIG_PATH_INFO::default();
        path.sourceInfo.adapterId = luid;
        path.sourceInfo.id = source;
        path.targetInfo.adapterId = luid;
        path.targetInfo.id = target;
        path.targetInfo.targetAvailable = true.into();
        path.flags = if active { DISPLAYCONFIG_PATH_ACTIVE } else { 0 };
        path
    };
    // Target 10 is active on source 0, missed by `identified_monitors` (e.g. failed
    // GET_SOURCE_NAME), but matched by target name and assigned source 1.
    let active_src0 = path(0, 10, true);
    let assigned_src1 = path(1, 10, false);
    let mut chosen = vec![assigned_src1];
    keep_unidentified_active(&[active_src0], &[], &mut chosen);
    assert_eq!(chosen.len(), 1);
    assert_eq!((chosen[0].targetInfo.id, chosen[0].sourceInfo.id), (10, 1));

    let all = [active_src0, assigned_src1];
    let candidates = [(vec![active_src0, assigned_src1], Some(1), true)];
    let resolved = active_paths_with_unidentified(&all, &[], &candidates).unwrap();
    assert_eq!(resolved.len(), 1);
    assert_eq!(
        (resolved[0].targetInfo.id, resolved[0].sourceInfo.id),
        (10, 1)
    );
}
