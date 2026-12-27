use super::*;
use crate::state::test_support::Fixture;
use butterpollo_media_policy::rtsp::Negotiated;
use butterpollo_session::session_history::REASON_ENDED;
use serde_json::json;

const PERM: u32 = 0x071f1f00;
const DAY: u64 = 24 * 60 * 60;

/// A device that asks for 80 Mbps.
struct Tv {
    f: Fixture,
    client: Client,
}

impl Tv {
    fn new() -> Self {
        let f = Fixture::new();
        let client = f.client(PERM);
        Self { f, client }
    }

    /// Half an hour that ended `days_ago`, with `lost` seconds of lost pictures.
    fn stream(&self, days_ago: u64, lost: Option<u32>) {
        self.stream_of(days_ago, lost, 0);
    }

    /// [`Self::stream`] of an app with these `moonlight_features`.
    fn stream_of(&self, days_ago: u64, lost: Option<u32>, moonlight_features: u32) {
        let h = &self.f.host;
        let client = clients(h)
            .into_iter()
            .find(|client| client.uuid == self.client.uuid)
            .unwrap();
        let config = Negotiated {
            configured_bitrate_kbps: 80_000,
            moonlight_features,
            ..Negotiated::default()
        };
        let session = Session::new(self.f.launch(client, Role::Stream), config);
        for second in 0..lost.unwrap_or(0) {
            h.stream_tips
                .sample(&session.launch.id, u64::from(second) + 1);
        }
        let ended = (now() - days_ago * DAY) * 1000;
        let entry = Entry {
            id: session.launch.id.clone(),
            device: self.client.uuid.clone(),
            device_name: self.client.name.clone(),
            role: "stream".into(),
            transport: "moonlight".into(),
            codec: "hevc".into(),
            width: 3840,
            height: 2160,
            fps: 60,
            bitrate_kbps: 40_000,
            requested_bitrate_kbps: 40_000,
            loss_percent: lost.map(|_| 0.4),
            end_reason: REASON_ENDED.into(),
            ended_unix_ms: ended,
            duration_ms: 1_800_000,
            ..Default::default()
        };
        super::ended(h, &session, &entry);
        h.stream_tips.flush();
    }

    /// The tip after four evenings that lost pictures.
    fn tip(&self) -> Tip {
        self.tip_since(0)
    }

    /// [`Self::tip`], with the last of the evenings `days_ago`.
    fn tip_since(&self, days_ago: u64) -> Tip {
        for evening in (0..4).rev() {
            self.stream(days_ago + evening, Some(90));
        }
        view(&self.f.host).tip.unwrap()
    }

    /// Moves the answer five days back: four evenings judge a change, and none is in the future.
    fn answered_five_days_ago(&self) {
        let mut tips = lock(&self.f.host.stream_tips.tips);
        let mut saved = serde_json::to_value(&*tips).unwrap();
        saved["book"]["trial"]["started"] = json!(now() - 5 * DAY);
        *tips = Tips::parse(&serde_json::to_vec(&saved).unwrap());
    }

    fn set(&self, limit: Value) {
        let mut paired = self.f.host.paired.write().unwrap();
        device_overrides::set_client_config_override(&mut paired.clients[0], SETTING, limit)
            .unwrap();
    }

    fn overrides(&self) -> Option<Value> {
        clients(&self.f.host)[0]
            .extra
            .get("config_overrides")
            .cloned()
    }

    fn file(&self) -> PathBuf {
        self.f.host.directory.join(FILE)
    }
}

#[test]
fn a_tip_is_applied_to_the_one_device_and_undone_to_nothing() {
    let tv = Tv::new();
    let h = &tv.f.host;
    assert_eq!(view(h), View::default());
    let tip = tv.tip();
    assert_eq!((tip.from_kbps, tip.to_kbps), (80_000, 55_000));
    assert_eq!((tip.now.troubled, tip.now.streams), (4, 4));
    assert_eq!(tip.device, "Parity device");
    assert!(!tip.missed);

    let after = answer(h, &tip.id, Answer::Accept).unwrap();
    assert_eq!(after.tip, None);
    let change = after.applied.unwrap();
    assert_eq!(change.kbps, 55_000);
    assert!(!change.id.is_empty());
    assert_ne!(change.id, tip.id);
    assert_eq!(tv.overrides(), Some(json!({"max_bitrate": 55_000})));
    let saved = std::fs::read_to_string(&h.paired_path).unwrap();
    assert!(saved.contains("55000"), "saved, not only in memory");
    // The answer survives a restart of the host.
    let tips = Tips::parse(&std::fs::read(tv.file()).unwrap());
    assert_eq!(tips.applied.unwrap().previous, None);

    assert_eq!(undo(h, &change.id).unwrap(), View::default());
    assert_eq!(tv.overrides(), None, "as if it had never been there");
    assert!(undo(h, &change.id).is_err());
}

#[test]
fn ok_puts_the_card_away_and_leaves_the_change_and_its_check() {
    let tv = Tv::new();
    let h = &tv.f.host;
    assert!(done(h, "gone").is_err());
    let tip = tv.tip_since(6);
    let change = answer(h, &tip.id, Answer::Accept).unwrap().applied.unwrap();
    let limit = tv.overrides();
    assert_eq!(done(h, &change.id).unwrap(), View::default());
    assert!(done(h, &change.id).is_err());
    assert!(undo(h, &change.id).is_err());
    assert_eq!(view(h), View::default());
    let saved = Tips::parse(&std::fs::read(tv.file()).unwrap());
    assert!(saved.applied.is_some_and(|applied| applied.seen));
    assert_eq!(tv.overrides(), limit);
    // It did not help: the way back is still offered.
    tv.answered_five_days_ago();
    for evening in (0..4).rev() {
        tv.stream(evening, Some(90));
    }
    assert!(view(h).tip.is_some_and(|tip| tip.missed));
}

#[test]
fn undo_brings_back_exactly_the_limit_before() {
    for before in [json!("90000"), json!(90_000)] {
        let tv = Tv::new();
        tv.set(before.clone());
        let tip = tv.tip();
        let change = answer(&tv.f.host, &tip.id, Answer::Accept)
            .unwrap()
            .applied
            .unwrap();
        assert_eq!(tv.overrides(), Some(json!({"max_bitrate": 55_000})));
        undo(&tv.f.host, &change.id).unwrap();
        assert_eq!(tv.overrides(), Some(json!({"max_bitrate": before})));
    }
}

#[test]
fn undo_refuses_after_a_newer_change_and_leaves_it() {
    let tv = Tv::new();
    let h = &tv.f.host;
    let tip = tv.tip();
    let change = answer(h, &tip.id, Answer::Accept).unwrap().applied.unwrap();
    tv.set(json!(70_000));
    let refused = undo(h, &change.id).unwrap_err();
    assert_eq!(refused.to_string(), CHANGED);
    assert_eq!(tv.overrides(), Some(json!({"max_bitrate": 70_000})));
    assert_eq!(view(h), View::default());
}

#[test]
fn a_change_that_did_not_help_offers_the_way_back() {
    let tv = Tv::new();
    let h = &tv.f.host;
    let tip = tv.tip_since(6);
    let change = answer(h, &tip.id, Answer::Accept).unwrap().applied.unwrap();
    tv.answered_five_days_ago();
    for days_ago in (0..4).rev() {
        tv.stream(days_ago, Some(120));
    }
    let back = view(h).tip.unwrap();
    assert!(back.missed);
    assert!(undo(h, &change.id).is_err());
    assert!(done(h, &change.id).is_err());
    assert_eq!((back.from_kbps, back.to_kbps), (55_000, 80_000));
    assert_eq!(
        answer(h, &back.id, Answer::Accept).unwrap(),
        View::default()
    );
    assert_eq!(tv.overrides(), None);
}

#[test]
fn an_app_that_announced_its_reports_and_sent_none_lost_nothing() {
    for (features, still_checking) in [(FEC_STATUS_FEATURE, false), (0, true)] {
        let tv = Tv::new();
        let tip = tv.tip_since(6);
        answer(&tv.f.host, &tip.id, Answer::Accept).unwrap();
        tv.answered_five_days_ago();
        for days_ago in (0..4).rev() {
            tv.stream_of(days_ago, None, features);
        }
        let tips = lock(&tv.f.host.stream_tips.tips);
        assert_eq!(tips.book.checking().is_some(), still_checking, "{features}");
        // The limit helped and stays.
        assert_eq!(tv.overrides(), Some(json!({"max_bitrate": 55_000})));
    }
}

#[test]
fn no_thanks_changes_no_setting() {
    let tv = Tv::new();
    let tip = tv.tip();
    assert_eq!(
        answer(&tv.f.host, &tip.id, Answer::Dismiss).unwrap(),
        View::default()
    );
    assert_eq!(tv.overrides(), None);
    assert!(answer(&tv.f.host, &tip.id, Answer::Accept).is_err());
    assert_eq!(tv.overrides(), None);
}

#[test]
fn a_device_that_cannot_be_saved_leaves_nothing_half_done() {
    let tv = Tv::new();
    let tip = tv.tip();
    let before = std::fs::read(tv.file()).unwrap();
    // A folder in the file's place refuses the write.
    let paired = &tv.f.host.paired_path;
    std::fs::remove_file(paired).unwrap();
    std::fs::create_dir_all(paired.join("child")).unwrap();
    assert!(answer(&tv.f.host, &tip.id, Answer::Accept).is_err());
    assert_eq!(tv.overrides(), None);
    assert_eq!(std::fs::read(tv.file()).unwrap(), before);
    assert_eq!(view(&tv.f.host).tip.unwrap().id, tip.id, "still on offer");
}

#[test]
fn nothing_shows_while_a_device_streams() {
    let tv = Tv::new();
    let tip = tv.tip();
    let live = tv.f.session(tv.client.clone(), Role::Stream);
    assert_eq!(view(&tv.f.host), View::default());
    tv.f.host
        .sessions
        .lock()
        .unwrap()
        .active
        .remove(&live.launch.id);
    assert_eq!(view(&tv.f.host).tip.unwrap().id, tip.id);
}

#[test]
fn a_device_whose_app_gives_tips_is_left_alone() {
    let tv = Tv::new();
    let h = &tv.f.host;
    let agent = |name: &str| {
        lock(&h.client_agents).insert(tv.client.uuid.clone(), name.into());
    };
    agent("Moonlight/6.1");
    let tip = tv.tip();
    // The owner installs a Nightjar that gives tips itself: silent at once.
    agent("Nightjar");
    assert_eq!(view(h), View::default());
    assert!(answer(h, &tip.id, Answer::Accept).is_err());
    let records = lock(&h.stream_tips.tips).book.records().len();
    tv.stream(0, Some(90));
    assert_eq!(lock(&h.stream_tips.tips).book.records().len(), records);
}

#[test]
fn a_game_with_its_own_bitrate_says_nothing_about_the_device() {
    let tv = Tv::new();
    tv.f.host.apps.write().unwrap()[0].extra.insert(
        device_overrides::CONFIG.into(),
        json!({"max_bitrate": 100_000}),
    );
    for days_ago in (0..4).rev() {
        tv.stream(days_ago, Some(90));
    }
    assert_eq!(view(&tv.f.host), View::default());
}

#[test]
fn a_setting_changed_by_hand_silences_the_tip_until_a_stream_ran_with_it() {
    let tv = Tv::new();
    tv.tip();
    tv.set(json!(40_000));
    assert_eq!(view(&tv.f.host), View::default());
}

#[test]
fn turning_the_tips_off_deletes_them() {
    let tv = Tv::new();
    let h = &tv.f.host;
    tv.tip();
    assert!(tv.file().exists());
    h.config
        .write()
        .unwrap()
        .values
        .insert("stream_tips".into(), "false".into());
    settings_saved(h);
    assert!(!tv.file().exists());
    tv.stream(0, Some(90));
    assert_eq!(view(h), View::default());
    assert!(!tv.file().exists());
}

#[test]
fn the_housekeeping_tick_counts_seconds_with_lost_pictures() {
    let tips = StreamTips::load(&std::env::temp_dir().join("no-such-profile"));
    for total in [0, 0, 3, 3, 4, 4] {
        tips.sample("a", total);
    }
    // Three pictures lost in one second are one such second.
    assert_eq!(lock(&tips.lost)["a"], (4, 2));
}

#[test]
fn auto_needs_a_visible_offer_and_can_be_undone_after_a_restart() {
    let tv = Tv::new();
    let h = &tv.f.host;
    let tip = tv.tip();
    assert!(tip.automatic);
    assert_eq!(tv.overrides(), None, "a read never changes the device");
    let changed = adjust(h, &tip.id).unwrap().applied.unwrap();
    assert!(changed.automatic);
    assert_eq!(changed.kbps, 55_000);
    assert_eq!(tv.overrides(), Some(json!({"max_bitrate": 55_000})));
    assert!(adjust(h, &tip.id).is_err());
    let saved = Tips::parse(&std::fs::read(tv.file()).unwrap());
    assert!(saved.book.automatic_trial());
    *lock(&h.stream_tips.tips) = saved;
    assert_eq!(view(h).applied.as_ref(), Some(&changed));
    assert_eq!(undo(h, &changed.id).unwrap(), View::default());
    assert_eq!(tv.overrides(), None);
    assert!(!lock(&h.stream_tips.tips).book.automatic_trial());
}

#[test]
fn stale_actions_cannot_touch_a_replacement_even_at_the_same_rate_and_time() {
    for other_device in [false, true] {
        let mut tv = Tv::new();
        let h = &tv.f.host;
        let first = adjust(h, &tv.tip().id).unwrap().applied.unwrap();
        let at = lock(&h.stream_tips.tips).applied.as_ref().unwrap().at;
        // Turning tips off clears the book and its automatic limit. A new trial can
        // now repeat even the very same offer while another tab still has the old card.
        disable(&tv);
        h.config
            .write()
            .unwrap()
            .values
            .insert("stream_tips".into(), "true".into());
        if other_device {
            tv.client.uuid = "tablet".into();
            tv.client.name = "Tablet".into();
            h.paired.write().unwrap().clients[0] = tv.client.clone();
        }
        let offer = tv.tip();
        let current = adjust(h, &offer.id).unwrap().applied.unwrap();
        lock(&h.stream_tips.tips).applied.as_mut().unwrap().at = at;
        assert_eq!(current.kbps, first.kbps);
        assert_ne!(current.id, first.id);
        let saved = std::fs::read(tv.file()).unwrap();
        for id in ["", &offer.id, &first.id] {
            assert!(undo(h, id).is_err());
            assert!(done(h, id).is_err());
        }
        assert_eq!(std::fs::read(tv.file()).unwrap(), saved);
        assert_eq!(view(h).applied.as_ref(), Some(&current));
        assert_eq!(tv.overrides(), Some(json!({"max_bitrate": 55_000})));
        assert_eq!(undo(h, &current.id).unwrap(), View::default());
        assert_eq!(tv.overrides(), None);
    }
}

#[test]
fn a_saved_change_without_an_id_gets_one_on_first_view_and_keeps_its_previous_limit() {
    let tv = Tv::new();
    let h = &tv.f.host;
    tv.set(json!("90000"));
    let old = answer(h, &tv.tip().id, Answer::Accept)
        .unwrap()
        .applied
        .unwrap();
    let mut saved: Value = serde_json::from_slice(&std::fs::read(tv.file()).unwrap()).unwrap();
    saved["applied"].as_object_mut().unwrap().remove("id");
    write_json(&tv.file(), &saved).unwrap();
    *lock(&h.stream_tips.tips) = Tips::parse(&std::fs::read(tv.file()).unwrap());
    assert!(undo(h, "").is_err());
    assert!(done(h, "").is_err());
    let change = view(h).applied.unwrap();
    assert!(!change.id.is_empty());
    assert_ne!(change.id, old.id);
    *lock(&h.stream_tips.tips) = Tips::parse(&std::fs::read(tv.file()).unwrap());
    assert_eq!(view(h).applied.as_ref(), Some(&change));
    undo(h, &change.id).unwrap();
    assert_eq!(tv.overrides(), Some(json!({"max_bitrate": "90000"})));
}

#[test]
fn auto_leaves_fixed_rates_and_personal_limits_for_the_player() {
    for (key, value) in [("bitrate_adaptation", "off"), ("max_bitrate", "100000")] {
        let tv = Tv::new();
        let h = &tv.f.host;
        h.config
            .write()
            .unwrap()
            .values
            .insert(key.into(), value.into());
        let tip = tv.tip();
        assert!(!tip.automatic);
        assert!(adjust(h, &tip.id).is_err());
        assert_eq!(tv.overrides(), None);
        let change = answer(h, &tip.id, Answer::Accept).unwrap().applied.unwrap();
        assert!(!change.automatic);
    }
    let tv = Tv::new();
    tv.set(json!(90_000));
    let tip = tv.tip();
    assert!(!tip.automatic);
    assert!(adjust(&tv.f.host, &tip.id).is_err());
    assert_eq!(tv.overrides(), Some(json!({"max_bitrate": 90_000})));
}

#[test]
fn auto_rechecks_new_streams_and_preferences_after_the_card_loaded() {
    let tv = Tv::new();
    let h = &tv.f.host;
    let tip = tv.tip();
    let live = tv.f.session(tv.client.clone(), Role::Stream);
    assert!(adjust(h, &tip.id).is_err());
    lock(&h.sessions).active.remove(&live.launch.id);
    let transition = h.transition().unwrap();
    assert!(adjust(h, &tip.id).is_err());
    drop(transition);
    assert_eq!(tv.overrides(), None);
    tv.set(json!(70_000));
    assert!(adjust(h, &tip.id).is_err());
    assert_eq!(tv.overrides(), Some(json!({"max_bitrate": 70_000})));
}

fn disable(tv: &Tv) {
    let h = &tv.f.host;
    h.config
        .write()
        .unwrap()
        .values
        .insert("stream_tips".into(), "false".into());
    settings_saved(h);
}

#[test]
fn disabling_tips_restores_only_the_unchanged_automatic_limit() {
    for case in ["auto", "manual", "edited"] {
        let tv = Tv::new();
        let h = &tv.f.host;
        let tip = tv.tip();
        if case == "manual" {
            answer(h, &tip.id, Answer::Accept).unwrap();
        } else {
            adjust(h, &tip.id).unwrap();
        }
        if case == "edited" {
            tv.set(json!(39_000));
        }
        disable(&tv);
        let expected = match case {
            "auto" => None,
            "edited" => Some(json!({"max_bitrate": 39_000})),
            _ => Some(json!({"max_bitrate": 55_000})),
        };
        assert_eq!(tv.overrides(), expected, "{case}");
        assert!(!tv.file().exists());
        assert_eq!(view(h), View::default());
    }
}

#[test]
fn startup_finishes_disabling_tips_after_a_failed_device_save() {
    let tv = Tv::new();
    let h = &tv.f.host;
    let tip = tv.tip();
    adjust(h, &tip.id).unwrap();
    let paired = &h.paired_path;
    let saved = std::fs::read(paired).unwrap();
    std::fs::remove_file(paired).unwrap();
    std::fs::create_dir_all(paired.join("child")).unwrap();
    disable(&tv);
    assert_eq!(view(h), View::default());
    assert!(tv.file().exists(), "even a read keeps the Undo record");
    assert_eq!(tv.overrides(), Some(json!({"max_bitrate": 55_000})));
    std::fs::remove_dir_all(paired).unwrap();
    std::fs::write(paired, saved).unwrap();
    std::fs::write(&h.config_path, "stream_tips = false\n").unwrap();
    let restarted = Host::load(h.directory.clone(), h.assets.clone(), None).unwrap();
    assert_eq!(clients(&restarted).len(), 1);
    assert_eq!(own_limit(&clients(&restarted)[0]), None);
    assert!(!tv.file().exists());
    // A later manual limit must survive a second restart.
    let mut state = restarted.paired.write().unwrap();
    device_overrides::set_client_config_override(&mut state.clients[0], SETTING, json!(42_000))
        .unwrap();
    state.save(&restarted.paired_path).unwrap();
    drop(state);
    let next = Host::load(h.directory.clone(), h.assets.clone(), None).unwrap();
    assert_eq!(own_limit(&clients(&next)[0]), Some(json!(42_000)));
}
