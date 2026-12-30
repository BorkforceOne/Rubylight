use super::*;

/// The tests that set the global [`CATALOG`] hold this across their set, call and clear: it is one
/// for the whole test process, and the test threads may otherwise read each other's games.
static CATALOG_TEST: Mutex<()> = Mutex::new(());

fn catalog_test() -> std::sync::MutexGuard<'static, ()> {
    CATALOG_TEST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[test]
fn background_play_requires_a_complete_snapshot_and_a_known_file_action() {
    let _catalog = catalog_test();
    let id = "550e8400-e29b-41d4-a716-446655440000";
    for (complete, play, args, allowed) in [
        (false, true, json!(""), false),
        (true, false, json!(""), false),
        (true, true, json!(["-server"]), false),
        (true, true, json!(""), true),
    ] {
        let line = json!({"type":"games", "payload":[{
            "id":id, "installed":true, "installDir":r"D:\Games\Duck",
            "exe":r"D:\Games\Duck\Duck.exe", "args":args, "filePlay":play
        }]});
        let Message::Games(games) = playnite::parse(&line.to_string()) else {
            panic!("expected a games batch");
        };
        *CATALOG.lock().unwrap() = Catalog {
            games,
            can_prune: complete,
            ..Default::default()
        };
        let result = background_game(id, r"C:\Windows");
        *CATALOG.lock().unwrap() = Catalog::default();
        assert_eq!(result.is_ok(), allowed);
    }
}

#[test]
fn last_played_is_per_game_zero_for_never_and_absent_when_unknown() {
    let _catalog = catalog_test();
    let game = |id: &str, at: Option<i64>| Game {
        id: id.into(),
        last_played: at,
        ..Game::default()
    };
    CATALOG.lock().unwrap().games = vec![
        game("AA-bb", Some(1_788_025_796)),
        game("cc", None),
        game("dd", Some(-5)),
        Game {
            last_played_unknown: true,
            ..game("ee", None)
        },
    ];
    let played = last_played();
    CATALOG.lock().unwrap().games.clear();
    assert_eq!(
        played,
        [
            ("playnite:aa-bb".to_owned(), 1_788_025_796),
            ("playnite:cc".to_owned(), 0),
            ("playnite:dd".to_owned(), 0),
        ]
    );
}

#[test]
fn playtime_is_per_game_and_absent_when_not_sent() {
    let _catalog = catalog_test();
    let game = |id: &str, minutes: Option<u64>| Game {
        id: id.into(),
        playtime_minutes: minutes,
        ..Game::default()
    };
    CATALOG.lock().unwrap().games = vec![
        game("AA-bb", Some(90)),
        game("cc", Some(0)),
        game("dd", None),
    ];
    let minutes = playtime();
    CATALOG.lock().unwrap().games.clear();
    assert_eq!(
        minutes,
        [
            ("playnite:aa-bb".to_owned(), 90),
            ("playnite:cc".to_owned(), 0),
        ]
    );
}

fn launch_state() -> LaunchState {
    LaunchState::default()
}
fn status(name: &str, id: &str) -> Message {
    playnite::parse(
        &json!({"type":"status","status":{"name":name,"id":id,"installDir":"C:/Games/Nightfire"}})
            .to_string(),
    )
}
#[test]
fn a_stop_before_start_does_not_end_the_stream() {
    let mut state = launch_state();
    state.status("game", status("gameStopped", "game"));
    assert_eq!(state.phase, Phase::Starting);
}
#[test]
fn a_lost_plugin_connection_is_not_a_game_exit() {
    let mut state = launch_state();
    state.status("game", status("gameStarted", "game"));
    state.disconnected();
    assert_eq!(state.phase, Phase::Running);
}
#[test]
fn store_handoffs_and_transient_stops_wait_for_the_real_game_exit() {
    let mut state = launch_state();
    let at = Instant::now();
    state.status("game", status("gameStarted", "game"));
    state.status("game", status("gameStopped", "game"));
    state.poll(at, Some(false));
    state.poll(at + EXIT_GRACE - Duration::from_secs(1), Some(true));
    assert_eq!(state.phase, Phase::Running);
    state.poll(at + Duration::from_secs(30), Some(false));
    state.poll(at + Duration::from_secs(44), Some(false));
    assert_eq!(state.phase, Phase::Running);
    state.poll(at + Duration::from_secs(45), Some(false));
    assert_eq!(state.phase, Phase::Exited);
}
#[test]
fn closing_playnite_tracks_the_game_until_its_process_exits() {
    let mut state = launch_state();
    let at = Instant::now();
    state.status("game", status("gameStarted", "game"));
    state.status("game", status("playniteExiting", ""));
    state.poll(at, Some(true));
    state.poll(at + Duration::from_secs(1), Some(false));
    assert_eq!(state.phase, Phase::Running);
    state.poll(at + Duration::from_secs(1) + EXIT_GRACE, Some(false));
    assert_eq!(state.phase, Phase::Exited);
}
#[test]
fn unknown_and_slow_launches_remain_open_and_accept_late_start_events() {
    let mut state = launch_state();
    assert!(!state.start_timeout(START_TIMEOUT - Duration::from_secs(1)));
    assert!(state.start_timeout(START_TIMEOUT));
    assert_eq!(state.phase, Phase::Untracked);
    state.status("game", status("gameStarted", "game"));
    assert_eq!(state.phase, Phase::Running);
    state.disconnected();
    let at = Instant::now();
    state.poll(at, Some(false));
    state.poll(at + START_TIMEOUT, Some(false));
    assert_eq!(state.phase, Phase::Untracked);
}
#[test]
fn unrelated_or_missing_game_ids_cannot_end_the_stream() {
    let mut state = launch_state();
    state.status("game", status("gameStarted", "{GAME}"));
    for id in ["other", ""] {
        state.status("game", status("gameStopped", id));
        assert!(!state.verifying());
    }
    state.status("game", status("stopRequested", "game"));
    assert_eq!(state.phase, Phase::Stopping);
}
#[test]
fn failed_process_checks_do_not_count_towards_exit_grace() {
    let mut state = launch_state();
    state.status("game", status("gameStarted", "game"));
    state.status("game", status("gameStopped", "game"));
    let at = Instant::now();
    state.poll(at, Some(false));
    state.poll(at + EXIT_GRACE, None);
    state.poll(at + EXIT_GRACE + Duration::from_secs(1), Some(false));
    assert_eq!(state.phase, Phase::Running);
}
/// Issue #83: how long a closed game's stream stays is `playnite_exit_wait_secs`, which
/// was a fixed 15 s whatever the settings said.
#[test]
fn a_closed_games_stream_ends_after_the_wait_that_is_set() {
    let closed = |wait: u64| {
        let mut state = LaunchState {
            exit_grace: ExitGrace(Duration::from_secs(wait)),
            ..Default::default()
        };
        state.status("game", status("gameStarted", "game"));
        state.status("game", status("gameStopped", "game"));
        state
    };
    let at = Instant::now();
    let mut state = closed(5);
    state.poll(at, Some(false));
    state.poll(at + Duration::from_secs(4), Some(false));
    assert_eq!(state.phase, Phase::Running);
    state.poll(at + Duration::from_secs(5), Some(false));
    assert_eq!(state.phase, Phase::Exited);
    // 0 ends the stream at the first check that finds no process of the game.
    let mut at_once = closed(0);
    at_once.poll(at, Some(true));
    assert_eq!(at_once.phase, Phase::Running);
    at_once.poll(at + Duration::from_secs(1), Some(false));
    assert_eq!(at_once.phase, Phase::Exited);
    assert_eq!(LaunchState::default().exit_grace.0, Duration::from_secs(15));
}
/// Issue #82: a Playnite game's processes were never recorded for its swapped settings
/// files, so every stream of one ended with the "no process was seen" warning.
#[test]
fn a_running_games_new_processes_are_found_once_for_its_settings_files() {
    let process = |pid, started| butterpollo_session::steam::Process {
        pid,
        parent: 1,
        started,
        name: String::new(),
    };
    let programs = BTreeMap::from([
        (10, "C:\\Games\\Nightfire\\Nightfire.exe"),
        (11, "C:\\Games\\Nightfire\\bin\\Crash Reporter.exe"),
        (12, "C:\\Windows\\explorer.exe"),
        (13, "C:\\Games\\Nightfire\\Nightfire.exe"),
        (14, "C:\\Program Files (x86)\\Steam\\steam.exe"),
    ]);
    let reads = std::cell::Cell::new(0);
    let program = |pid: u32| {
        reads.set(reads.get() + 1);
        programs.get(&pid).map(|program| (*program).to_owned())
    };
    let game = ("C:/Games/Nightfire", "");
    let at = Instant::now();
    // Process 13 is the game left running at the desk before this launch.
    let mut watch = GameWatch::new(&[process(13, 5)], at);
    assert!(watch.due(at));
    // The launcher is up, the game not yet; process 15 cannot be read.
    let starting = [
        process(12, 90),
        process(13, 5),
        process(14, 95),
        process(15, 96),
    ];
    assert!(watch.scan(at, game, &starting, program).is_empty());
    assert!(watch.due(at + WATCH_SOON), "looked for again at once");
    let started = at + WATCH_SOON;
    let running = [
        process(10, 100),
        process(12, 90),
        process(13, 5),
        process(14, 95),
        process(15, 96),
    ];
    reads.set(0);
    assert_eq!(
        watch.scan(started, game, &running, program),
        [Watched {
            pid: 10,
            started: 100,
            program: "C:\\Games\\Nightfire\\Nightfire.exe".into(),
        }]
    );
    assert_eq!(reads.get(), 2, "the new process and the unreadable one");
    assert!(!watch.due(started + WATCH_SOON));
    assert!(watch.due(started + WATCH_LATER));
    // A helper it starts later is found; the game is not returned a second time.
    let helper = [process(10, 100), process(11, 200), process(13, 5)];
    let found = watch.scan(started + WATCH_LATER, game, &helper, program);
    assert_eq!(found.iter().map(|p| p.pid).collect::<Vec<_>>(), [11]);
    // Another game from the fullscreen menu: its processes are looked for afresh.
    let other = ("C:/Games/Other", "");
    assert!(
        watch
            .scan(started + WATCH_LATER, other, &helper, program)
            .is_empty()
    );
    assert!(watch.due(started + WATCH_LATER + WATCH_SOON));
    // A game that never shows a process is looked for less often after its first minute.
    let late = started + WATCH_LATER + WATCH_START;
    assert!(watch.scan(late, other, &helper, program).is_empty());
    assert!(!watch.due(late + WATCH_SOON));
    assert!(watch.due(late + WATCH_LATER));
    watch.failed(late + WATCH_LATER);
    assert!(!watch.due(late + WATCH_LATER + WATCH_SOON));
}

#[test]
fn fullscreen_waits_for_the_ui_and_ignores_the_short_lived_launcher() {
    let mut state = LaunchState {
        fullscreen: true,
        ..Default::default()
    };
    state.poll_fullscreen(false);
    assert!(!state.start_timeout(Duration::from_secs(8)));
    state.poll_fullscreen(true);
    assert!(!state.start_timeout(START_TIMEOUT + Duration::from_secs(1)));
    assert_eq!(state.phase, Phase::Starting);
    state.status("", status("playniteExiting", ""));
    assert_eq!(state.phase, Phase::Exited);
}

#[test]
fn fullscreen_without_a_plugin_focuses_once_and_ends_after_exit_grace() {
    let mut state = LaunchState {
        fullscreen: true,
        ..Default::default()
    };
    let at = Instant::now();
    state.poll_fullscreen_at(true, at);
    assert_eq!(state.take_focus(false), None);
    state.poll_fullscreen_at(true, at + Duration::from_secs(30));
    assert_eq!(state.take_focus(true), Some(true));
    assert_eq!(state.take_focus(true), None);
    let at = at + Duration::from_secs(30);
    state.poll_fullscreen_at(false, at);
    state.poll_fullscreen_at(true, at + EXIT_GRACE);
    assert_eq!(state.phase, Phase::Starting);
    assert!(!state.focus_menu);
    state.poll_fullscreen_at(false, at + EXIT_GRACE);
    state.poll_fullscreen_at(false, at + EXIT_GRACE * 2);
    assert_eq!(state.phase, Phase::Exited);
    assert!(!state.relaunch_menu(false));
}

#[test]
fn fullscreen_without_a_plugin_stays_with_a_game_that_closes_the_menu() {
    let mut state = LaunchState {
        fullscreen: true,
        ..Default::default()
    };
    let at = Instant::now();
    state.poll_menu(true, false, at);
    state.poll_menu(false, true, at + EXIT_GRACE);
    state.poll_menu(false, true, at + Duration::from_secs(60));
    assert_ne!(state.phase, Phase::Exited);
    assert!(!state.relaunch_menu(false));
    let end = at + Duration::from_secs(61);
    state.poll_menu(false, false, end);
    assert!(!state.relaunch_menu(false));
    state.poll_menu(false, false, end + EXIT_GRACE);
    assert!(state.relaunch_menu(false));
    assert!(!state.relaunch_menu(false));
    state.poll_menu(true, false, end + EXIT_GRACE * 2);
    assert!(state.focus_menu);
}

#[test]
fn fullscreen_returns_to_the_menu_after_a_game_and_can_launch_another() {
    let mut state = LaunchState {
        fullscreen: true,
        ..Default::default()
    };
    let at = Instant::now();
    state.poll_fullscreen(true);
    state.status("", status("gameStarted", "first"));
    state.status("", status("gameStopped", "other"));
    assert!(!state.verifying());
    state.status("", status("gameStopped", "first"));
    state.poll(at, Some(false));
    state.poll(at + EXIT_GRACE, Some(false));
    state.poll_fullscreen(true);
    assert_eq!(state.phase, Phase::Starting);
    assert!(state.game_id.is_empty());
    state.status("", status("gameStarted", "second"));
    assert_eq!(state.phase, Phase::Running);
    assert_eq!(state.game_id, "second");
}

#[test]
fn fullscreen_relaunch_during_exit_grace_uses_the_new_action() {
    let mut state = LaunchState {
        fullscreen: true,
        ..Default::default()
    };
    let start = |folder: &str, exe: &str| Message::Status {
        name: "gameStarted".into(),
        id: "same".into(),
        install_dir: folder.into(),
        exe: exe.into(),
    };
    state.status("", start("", "C:/Games/First.exe"));
    state.tracked_audio.insert(7, 42);
    state.tracked_audio_ready = true;
    state.status("", start("", ""));
    assert_eq!(state.exe, "C:/Games/First.exe", "partial replay");
    state.status("", start("C:/Games", "\"\""));
    assert_eq!(state.exe, "C:/Games/First.exe", "quoted empty action");
    state.status("", status("gameStopped", "same"));
    state.status("", start("D:/Emulator", ""));
    assert_eq!(state.process_folder(), "D:/Emulator");
    assert!(state.exe.is_empty());
    assert!(state.tracked_audio.is_empty());
    assert!(!state.tracked_audio_ready);
}

#[test]
fn a_started_game_and_the_returning_menu_ask_for_focus() {
    let mut state = LaunchState {
        fullscreen: true,
        ..Default::default()
    };
    let at = Instant::now();
    state.poll_fullscreen(true);
    assert!(std::mem::take(&mut state.focus_menu));
    state.poll_fullscreen(true);
    assert!(!state.focus_menu);
    state.status("", status("gameStarted", "game"));
    assert!(std::mem::take(&mut state.focus_game));
    state.status("", status("gameStopped", "game"));
    state.poll(at, Some(false));
    state.poll(at + EXIT_GRACE, Some(false));
    state.poll_fullscreen(true);
    assert!(state.focus_menu);
    assert!(!state.focus_game);
}

#[test]
fn fullscreen_hands_off_to_the_game_when_playnite_exits() {
    let mut state = LaunchState {
        fullscreen: true,
        ..Default::default()
    };
    let at = Instant::now();
    state.status("", status("gameStarted", "game"));
    state.disconnected();
    state.poll(at, Some(true));
    state.poll_fullscreen(false);
    assert_eq!(state.phase, Phase::Running);
    state.poll(at + Duration::from_secs(1), Some(false));
    state.poll(at + Duration::from_secs(1) + EXIT_GRACE, Some(false));
    state.poll_fullscreen(false);
    assert_eq!(state.phase, Phase::Exited);
    // The game ended with Playnite closed: back to the menu.
    assert!(state.relaunch_menu(false));
    assert_eq!(state.phase, Phase::Starting);
    assert!(state.game_id.is_empty());
    assert!(!state.relaunch_menu(false));
    state.poll_fullscreen(true);
    assert!(state.focus_menu);
}

#[test]
fn closing_playnite_fullscreen_after_a_menu_game_ends_the_stream() {
    // Issue #127: the plugin never reports the stop of a game started from the
    // fullscreen menu, so the phase is still Running when the user quits
    // Playnite after closing that game.
    let mut state = LaunchState {
        fullscreen: true,
        ..Default::default()
    };
    let at = Instant::now();
    state.poll_fullscreen(true);
    state.status("", status("gameStarted", "game"));
    state.status("", status("playniteExiting", ""));
    assert!(state.verifying());
    state.poll(at, Some(false));
    state.poll(at + EXIT_GRACE, Some(false));
    // The menu may still be shutting down: it is not kept.
    state.poll_fullscreen(true);
    assert_eq!(state.phase, Phase::Exited);
    // The user quit the menu: it is not started again.
    assert!(!state.relaunch_menu(false));
    assert_eq!(state.phase, Phase::Exited);
}

#[test]
fn a_game_still_running_as_playnite_fullscreen_closes_keeps_the_stream() {
    let mut state = LaunchState {
        fullscreen: true,
        ..Default::default()
    };
    let at = Instant::now();
    state.status("", status("gameStarted", "game"));
    state.status("", status("playniteExiting", ""));
    state.poll(at, Some(true));
    state.poll(at + EXIT_GRACE, Some(true));
    assert_eq!(state.phase, Phase::Running);
}

#[test]
fn closing_playnite_fullscreen_with_no_game_ends_the_stream() {
    let mut state = LaunchState {
        fullscreen: true,
        ..Default::default()
    };
    state.poll_fullscreen(true);
    state.status("", status("playniteExiting", ""));
    assert_eq!(state.phase, Phase::Exited);
    assert!(!state.relaunch_menu(false));
    let mut desktop = launch_state();
    desktop.status("game", status("gameStarted", "game"));
    desktop.status("game", status("gameStopped", "game"));
    let at = Instant::now();
    desktop.poll(at, Some(false));
    desktop.poll(at + EXIT_GRACE, Some(false));
    assert_eq!(desktop.phase, Phase::Exited);
    assert!(!desktop.relaunch_menu(false));
}

#[test]
fn fullscreen_connection_sets_environment_without_starting_a_second_game() {
    let env = BTreeMap::from([("SUNSHINE_CLIENT_WIDTH".into(), "1920".into())]);
    let fullscreen = launch_command("", &env);
    assert_eq!(fullscreen["command"], "set-environment");
    assert_eq!(fullscreen["env"]["SUNSHINE_CLIENT_WIDTH"], "1920");
    assert!(fullscreen.get("id").is_none());
    let game = launch_command("game", &env);
    assert_eq!(game["command"], "launch");
    assert_eq!(game["id"], "game");
    assert_eq!(game["env"], fullscreen["env"]);
}

#[test]
fn plugin_repairs_missing_and_partial_installs_without_downgrading() {
    let target = crate::state::test_support::test_temp_dir()
        .join(format!("butterpollo-playnite-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&target).unwrap();
    assert!(needs_update("0.4.14", &target));
    std::fs::write(target.join("extension.yaml"), "Version: 0.4.14").unwrap();
    assert!(needs_update("0.4.14", &target));
    std::fs::write(target.join("SunshinePlaynite.psm1"), "module").unwrap();
    assert!(!needs_update("0.4.14", &target));
    assert!(needs_update("0.4.15", &target));
    assert!(!needs_update("0.4.13", &target));
    std::fs::write(target.join("extension.yaml"), "Version: 0.4.14.2").unwrap();
    assert!(needs_update("0.4.14.3", &target));
    std::fs::write(target.join("extension.yaml"), "Version: 0.5.0").unwrap();
    std::fs::remove_file(target.join("SunshinePlaynite.psm1")).unwrap();
    // Library connectors advertise sync through the manifest without the launcher script.
    assert_eq!(version(&target).as_deref(), Some("0.5.0"));
    assert!(!plugin_present(&target));
    assert!(!needs_update("0.4.14", &target));
    let f = crate::state::test_support::Fixture::new();
    let status = status_with_plugin(&f.host, Some(&target));
    assert_eq!(status["installed"], true);
    assert_eq!(status["complete"], false);
    std::fs::write(target.join("SunshinePlaynite.psm1"), "module").unwrap();
    assert_eq!(status_with_plugin(&f.host, Some(&target))["complete"], true);
    std::fs::remove_dir_all(target).unwrap();
}

#[test]
fn plugin_copy_publishes_the_version_only_after_the_module() {
    let root = crate::state::test_support::test_temp_dir()
        .join(format!("butterpollo-playnite-{}", uuid::Uuid::new_v4()));
    let source = root.join("packaged");
    let target = root.join("Çağrı/Extensions/SunshinePlaynite");
    std::fs::create_dir_all(&source).unwrap();
    std::fs::create_dir_all(target.join("SunshinePlaynite.psm1")).unwrap();
    std::fs::write(source.join("extension.yaml"), "Version: 0.4.14").unwrap();
    std::fs::write(source.join("SunshinePlaynite.psm1"), "module").unwrap();
    std::fs::write(target.join("extension.yaml"), "Version: 0.4.13").unwrap();
    assert!(install_worker(&source, &target).is_err());
    assert_eq!(version(&target).as_deref(), Some("0.4.13"));
    std::fs::remove_dir(target.join("SunshinePlaynite.psm1")).unwrap();
    install_worker(&source, &target).unwrap();
    assert_eq!(version(&target).as_deref(), Some("0.4.14"));
    assert!(plugin_present(&target));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn failed_sync_retries_on_the_next_watch_tick() {
    let mut watch = Watch {
        playnite: None,
        settings: String::new(),
        synced: None,
        covers_waiting: false,
    };
    let at = Instant::now();
    assert!(
        sync_if_due(&mut watch, 1, "settings".into(), at, || bail!(
            "plugin still starting"
        ))
        .is_err()
    );
    assert!(watch.synced.is_none());
    let mut calls = 0;
    for seconds in [30, 60] {
        sync_if_due(
            &mut watch,
            1,
            "settings".into(),
            at + Duration::from_secs(seconds),
            || {
                calls += 1;
                Ok(Outcome {
                    changed: false,
                    games: 2,
                    covers_waiting: false,
                })
            },
        )
        .unwrap();
    }
    assert_eq!(calls, 1);
    assert_eq!(watch.synced, Some(at + Duration::from_secs(30)));
    // Ten minutes to the next sync, one while covers wait.
    let after = |seconds: u64| at + Duration::from_secs(30 + seconds);
    assert!(!watch.due(1, "settings", after(599)) && watch.due(1, "settings", after(600)));
    watch.covers_waiting = true;
    assert!(!watch.due(1, "settings", after(59)) && watch.due(1, "settings", after(60)));
}
#[test]
fn the_tick_keeps_the_fullscreen_entry_without_rewriting_the_library() {
    let f = crate::state::test_support::Fixture::new();
    *f.host.config.write().unwrap() =
        butterpollo_config::config::Config::parse("playnite_auto_sync=false").unwrap();
    let settings = Settings::from_config(&f.host.config.read().unwrap());
    let tick = || refresh_fullscreen(&f.host, &settings, Some(true), true);
    // The first tick adds the entry; after that the library on disk stays as it is, byte for
    // byte, and no new version is published.
    tick();
    let saved = std::fs::read(&f.host.apps_path).unwrap();
    let version = f.host.config_version.load(Ordering::Acquire);
    tick();
    tick();
    assert!(
        f.host
            .apps
            .read()
            .unwrap()
            .iter()
            .any(|app| app.name == "Playnite (Fullscreen)")
    );
    assert_eq!(std::fs::read(&f.host.apps_path).unwrap(), saved);
    assert_eq!(
        f.host.config_version.load(Ordering::Acquire),
        version,
        "the tick rewrote an unchanged library"
    );

    let includes = || {
        f.host
            .apps
            .read()
            .unwrap()
            .iter()
            .any(|a| a.name == "Playnite (Fullscreen)")
    };
    refresh_fullscreen(&f.host, &settings, None, true);
    assert!(includes());
    assert_eq!(std::fs::read(&f.host.apps_path).unwrap(), saved);
    refresh_fullscreen(&f.host, &settings, Some(false), true);
    assert!(!includes());
    tick();
    assert!(includes());
    crate::steam::update_library(&f.host, |apps, doc| {
        let i = apps
            .iter()
            .position(|a| a["name"] == "Playnite (Fullscreen)")
            .unwrap();
        crate::library::dismiss(doc, &[apps.remove(i)]);
        true
    })
    .unwrap();
    tick();
    assert!(!includes());
    crate::library::restore(&f.host, Some(&[playnite::FULLSCREEN_KEY.into()])).unwrap();
    tick();
    assert!(includes());
    refresh_fullscreen(&f.host, &settings, Some(true), false);
    assert!(!includes());
}

#[test]
fn running_guard_releases_flag_even_after_panic_and_watch_defers_while_streaming() {
    static TEST_FLAG: AtomicBool = AtomicBool::new(false);
    let outcome = std::panic::catch_unwind(|| {
        let _guard = RunningGuard::acquire(&TEST_FLAG).expect("initial acquire succeeds");
        assert!(
            RunningGuard::acquire(&TEST_FLAG).is_none(),
            "second acquire while held must be rejected"
        );
        panic!("simulated playnite sync panic");
    });
    assert!(outcome.is_err());
    assert!(
        !TEST_FLAG.load(Ordering::Acquire),
        "RAII guard must clear RUNNING flag on unwind"
    );
    assert!(RunningGuard::acquire(&TEST_FLAG).is_some());

    // While a stream is active, `playnite::watch` defers without modifying apps.
    let f = crate::state::test_support::Fixture::new();
    *f.host.config.write().unwrap() = butterpollo_config::config::Config::parse(
        "playnite_fullscreen_entry_enabled=true\nplaynite_auto_sync=false",
    )
    .unwrap();
    let _session = f.session(
        f.client(u32::MAX),
        butterpollo_session::session::Role::Stream,
    );
    let before = f.host.apps.read().unwrap().len();
    watch(&f.host);
    assert_eq!(f.host.apps.read().unwrap().len(), before);
}

// A 1x1 PNG: enough for the converter to prove a conversion happened.
const PNG_1X1: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0x00, 0x01, 0x00, 0x00,
    0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE,
    0x42, 0x60, 0x82,
];

#[test]
fn artwork_conversion_waits_when_the_pass_budget_is_spent() {
    let f = crate::state::test_support::Fixture::new();
    let source = crate::state::test_support::test_temp_dir().join(format!(
        "rubylight-playnite-png-{}.png",
        uuid::Uuid::new_v4()
    ));
    std::fs::write(&source, PNG_1X1).unwrap();
    std::fs::create_dir_all(f.host.directory.join("covers")).unwrap();
    let spent = crate::steam::CoverBudget::new(0, Duration::from_secs(60));
    assert!(
        png(
            &f.host,
            source.to_str().unwrap(),
            "playnite_budget_test",
            &spent
        )
        .is_none(),
        "a spent budget defers the conversion"
    );
    assert!(
        !f.host
            .directory
            .join("covers/playnite_budget_test.png")
            .exists(),
        "nothing was converted on the spent pass"
    );
    let budget = crate::steam::CoverBudget::new(1, Duration::from_secs(60));
    let converted = png(
        &f.host,
        source.to_str().unwrap(),
        "playnite_budget_test",
        &budget,
    );
    assert!(
        converted.is_some_and(|path| path.is_file()),
        "the next pass converts"
    );
    let _ = std::fs::remove_file(&source);
}

mod artwork_tests {
    use super::super::*;

    use super::PNG_1X1;

    #[test]
    fn playnite_png_rejects_reparse_junction_and_oversized_files_and_caches_valid_cover() {
        let f = crate::state::test_support::Fixture::new();
        let temp = crate::state::test_support::test_temp_dir()
            .join(format!("rubylight-playnite-hsc07-{}", uuid::Uuid::new_v4()));
        let real_dir = temp.join("RealArt");
        std::fs::create_dir_all(&real_dir).unwrap();
        let real_art = real_dir.join("cover.png");
        std::fs::write(&real_art, PNG_1X1).unwrap();

        let junction = temp.join("JunctionArt");
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        std::os::unix::fs::symlink(&real_dir, &junction).unwrap();
        #[cfg(windows)]
        {
            let status = std::process::Command::new("cmd")
                .args([
                    "/C",
                    "mklink",
                    "/J",
                    &junction.to_string_lossy(),
                    &real_dir.to_string_lossy(),
                ])
                .status()
                .unwrap();
            assert!(status.success(), "mklink /J failed");
        }

        let budget = crate::steam::CoverBudget::new(4, Duration::from_secs(60));
        assert!(
            png(
                &f.host,
                junction.join("cover.png").to_str().unwrap(),
                "playnite_junction",
                &budget,
            )
            .is_none(),
            "reparse-point junction source must be rejected"
        );
        assert!(
            !f.host
                .directory
                .join("covers/playnite_junction.png")
                .exists()
        );

        let oversized = temp.join("oversized.png");
        let file = std::fs::File::create(&oversized).unwrap();
        file.set_len(butterpollo_win_graphics::image::MAX_SOURCE_BYTES + 1)
            .unwrap();
        drop(file);
        assert!(
            png(
                &f.host,
                oversized.to_str().unwrap(),
                "playnite_oversized",
                &budget,
            )
            .is_none(),
            "oversized artwork file must be rejected before reading"
        );

        let converted = png(
            &f.host,
            real_art.to_str().unwrap(),
            "playnite_valid",
            &budget,
        )
        .expect("valid local artwork converts");
        assert!(converted.is_file());
        let spent = crate::steam::CoverBudget::new(0, Duration::from_secs(60));
        assert_eq!(
            png(
                &f.host,
                real_art.to_str().unwrap(),
                "playnite_valid",
                &spent
            ),
            Some(converted)
        );
        let _ = std::fs::remove_dir_all(&temp);
    }
}

#[test]
fn launcher_sync_can_resolve_a_legacy_removal_before_playnite_sync_runs() {
    use butterpollo_session::library;
    let _catalog = catalog_test();
    let f = crate::state::test_support::Fixture::new();
    let mut epic = library::epic(include_bytes!(
        "../../../../core/session/src/library/fixtures/epic.item"
    ))
    .unwrap()
    .unwrap();
    epic.cover_url = None;
    let key = "playnite:legacy-cached";
    crate::steam::update_library(&f.host, |_, doc| {
        doc[library::DISMISSED] = json!([key]);
        true
    })
    .unwrap();
    *CATALOG.lock().unwrap() = Catalog {
        can_prune: true,
        games: vec![Game {
            id: "legacy-cached".into(),
            name: epic.name.clone(),
            plugin_name: "Epic Library".into(),
            installed: true,
            ..Default::default()
        }],
        ..Default::default()
    };
    let id = epic.id.clone();
    let change = crate::library::sync_games(
        &f.host,
        &Default::default(),
        vec![epic],
        &[library::Source::Epic],
    );
    *CATALOG.lock().unwrap() = Catalog::default();
    assert_eq!(change.unwrap().added, 0);
    assert_eq!(
        f.host.app_document.read().unwrap()["playnite-dismissed-epic"][key]["id"],
        id
    );
}

#[test]
fn steam_first_respects_legacy_playnite_tiles_and_removals_by_guid() {
    let _catalog = catalog_test();
    let doc = json!({"launcher-dismissed":["playnite:removed"]});
    let apps = [json!({"playnite-id":"Edited","name":"Other","cmd":"custom"})];
    *CATALOG.lock().unwrap() = Catalog {
        can_prune: true,
        games: [("edited", 570), ("removed", 571), ("other", 572)]
            .map(|(id, steam_id)| Game {
                id: id.into(),
                name: "Other".into(),
                steam_id: Some(steam_id),
                ..Default::default()
            })
            .into(),
        ..Default::default()
    };
    let keys = crate::library::steam_exclusions(&doc, &apps);
    *CATALOG.lock().unwrap() = Catalog::default();
    let present = butterpollo_session::steam::represented(&apps, &keys);
    assert_eq!(present, HashSet::from([570, 571]));
}

#[test]
fn late_alias_replacement_keeps_one_usable_playnite_launch() {
    use playnite::SyncMode::{AddOnly, Full};
    let game = |id: &str, installed| Game {
        id: id.into(),
        name: format!("Store {id}"),
        steam_id: Some(21690),
        installed,
        ..Default::default()
    };
    for cleanup in [true, false] {
        let mut settings = Settings::from_config(&Default::default());
        settings.remove_uninstalled = cleanup;
        settings.fullscreen_entry = Some(false);
        let sync = |apps: &mut Vec<Value>, games: &[Game], mode| {
            playnite::reconcile(apps, games, &settings, 10, &Artwork::new(), mode, &[])
        };
        for listed in [true, false] {
            let mut games = vec![game("new", true)];
            if listed {
                games.push(game("old", false));
            }
            for existing in [false, true] {
                for edit in ["auto", "rename", "command"] {
                    let manual = edit != "auto";
                    let mut apps = vec![];
                    sync(&mut apps, &[game("old", true)], Full);
                    if manual {
                        apps[0]["name"] = json!("My name");
                    }
                    if edit == "command" {
                        apps[0]["cmd"] = json!("mine.exe");
                        apps[0]["working-dir"] = json!("my-folder");
                    }
                    if existing {
                        let mut other = vec![];
                        sync(&mut other, &games, Full);
                        apps.extend(other);
                    }
                    if !listed {
                        sync(&mut apps, &games, AddOnly);
                        assert_eq!(apps[0]["playnite-id"], "old");
                    }
                    let f = crate::state::test_support::Fixture::new();
                    let host = &f.host;
                    let before = host.apps.read().unwrap().len();
                    crate::steam::update_apps(host, |values| {
                        values.extend(apps);
                        true
                    })
                    .unwrap();
                    let pass = || {
                        apply_catalog(host, &mut games.clone(), true, &settings, &Artwork::new())
                            .unwrap()
                    };
                    pass();
                    let doc = host.app_document.read().unwrap().clone();
                    let apps = &doc["apps"].as_array().unwrap()[before..];
                    assert_eq!(
                        apps.len(),
                        1,
                        "cleanup={cleanup} listed={listed} existing={existing} manual={manual}"
                    );
                    let app = &apps[0];
                    if edit == "command" {
                        assert_eq!(app["cmd"], "mine.exe");
                        assert_eq!(app["working-dir"], "my-folder");
                    } else {
                        assert_eq!(app["playnite-id"], "new");
                        assert_eq!(app["cmd"], "");
                        assert_eq!(app["working-dir"], "");
                    }
                    assert_eq!(app["playnite-steam-id"], "21690");
                    assert_eq!(app["name"], if manual { "My name" } else { "Store new" });
                    assert_eq!(
                        app["playnite-managed"],
                        if manual { "manual" } else { "auto" }
                    );
                    assert_eq!(app["uuid"], if manual { "OLD" } else { "NEW" });
                    assert!(
                        !pass(),
                        "{edit} listed={listed} existing={existing} cleanup={cleanup}"
                    );
                    assert_eq!(*host.app_document.read().unwrap(), doc);
                }
            }
        }
    }
}

#[test]
fn missing_guids_preserve_dismissals_manual_commands_and_stable_links() {
    let _guard = catalog_test();
    let doc = json!({
        "launcher-dismissed":["playnite:removed"],
        "playnite-steam-ids":{"playnite:removed":570,"playnite:edited":571}
    });
    let apps = [
        json!({"playnite-id":"removed","cmd":""}),
        json!({"playnite-id":"edited","cmd":"mine.exe"}),
        json!({"playnite-id":"linked","playnite-steam-id":"572","cmd":""}),
    ];
    *CATALOG.lock().unwrap() = Catalog {
        can_prune: true,
        ..Default::default()
    };
    let keys = crate::library::steam_exclusions(&doc, &apps);
    *CATALOG.lock().unwrap() = Catalog::default();
    let present = butterpollo_session::steam::represented(&apps, &keys);
    assert_eq!(present, HashSet::from([570, 571, 572]));
}

#[test]
fn late_alias_cached_identity_cannot_remove_the_only_steam_launch() {
    use butterpollo_session::steam;
    let _guard = catalog_test();
    let game = steam::Game {
        appid: 21690,
        name: "Steam game".into(),
        installed: true,
        ..Default::default()
    };
    let scan = steam::Discovery {
        games: vec![game.clone()],
        ..Default::default()
    };
    let mut settings = steam::Settings::from_config(&Default::default());
    for confirmed in [false, true] {
        let mut doc = json!({});
        if confirmed {
            doc["playnite-steam-ids"] = json!({"playnite:legacy":21690});
        }
        for (complete, guid, installed) in [
            (true, "legacy", false),
            (true, "legacy", true),
            (true, "replacement", true),
            (true, "", false),
            (false, "", false),
        ] {
            for existing in [true, false] {
                for cleanup in [true, false] {
                    settings.remove_uninstalled = cleanup;
                    let mut apps = vec![json!({"playnite-id":"legacy","name":"Edited","cmd":""})];
                    if existing {
                        steam::add_missing(
                            &mut apps,
                            &[&game],
                            &settings,
                            &Default::default(),
                            &[],
                        );
                    }
                    let pass = |apps: &mut Vec<Value>| {
                        *CATALOG.lock().unwrap() = Catalog {
                            can_prune: complete,
                            games: (!guid.is_empty())
                                .then(|| Game {
                                    id: guid.into(),
                                    installed,
                                    steam_id: Some(21690),
                                    ..Default::default()
                                })
                                .into_iter()
                                .collect(),
                            ..Default::default()
                        };
                        let keys = crate::library::steam_exclusions(&doc, apps);
                        *CATALOG.lock().unwrap() = Catalog::default();
                        steam::reconcile_checked(
                            apps,
                            &[&game],
                            &settings,
                            &Default::default(),
                            &keys,
                            &scan,
                        )
                    };
                    pass(&mut apps);
                    let blocked = if complete {
                        guid == "legacy" && installed
                    } else {
                        confirmed
                    };
                    let native = existing || !blocked;
                    assert_eq!(
                        apps.len(),
                        1 + usize::from(native),
                        "confirmed={confirmed} complete={complete} guid={guid} installed={installed} existing={existing} cleanup={cleanup}"
                    );
                    if native {
                        assert_eq!(apps[1]["cmd"], steam::launch_command(21690));
                    }
                    assert!(!pass(&mut apps));
                }
            }
        }
    }
}

#[test]
fn late_alias_export_retires_only_the_temporary_steam_tile_after_exit() {
    use butterpollo_session::steam;
    let _catalog = catalog_test();
    *CATALOG.lock().unwrap() = Catalog::default();
    for legacy in [
        "owned",
        "edited",
        "replacement",
        "dismissed",
        "manual",
        "external",
        "cover",
        "new-cover",
        "rename",
    ] {
        let f = crate::state::test_support::Fixture::new();
        let host = &f.host;
        let desktop = host.apps.read().unwrap()[0].clone();
        let before = host.apps.read().unwrap().len();
        let mut settings = Settings::from_config(&Default::default());
        settings.auto_sync = true;
        settings.fullscreen_entry = Some(false);
        let games = [Game {
            id: "cold".into(),
            name: "Playnite title".into(),
            steam_id: Some(21690),
            installed: true,
            ..Default::default()
        }];
        let store = steam::Game {
            appid: 21690,
            name: "Different".into(),
            installed: true,
            ..Default::default()
        };
        let edited = json!({"name":"My edit","cmd":"mine.exe","playnite-id":"cold","playnite-managed":"manual"});
        crate::steam::update_library(host, |apps, doc| {
            match legacy {
                "owned" => {
                    apps.push(json!({"name":"Old","synced-by":"playnite","playnite-id":"cold"}))
                }
                "edited" | "replacement" => apps.push(edited),
                _ => doc["launcher-dismissed"] = json!(["playnite:cold"]),
            }
            true
        })
        .unwrap();
        let original = host.app_document.read().unwrap()["apps"][before].clone();
        let steam_pass = || {
            crate::steam::update_library(host, |apps, doc| {
                steam::add_missing(
                    apps,
                    &[&store],
                    &steam::Settings::from_config(&Default::default()),
                    &Default::default(),
                    &crate::library::steam_exclusions(doc, apps),
                )
            })
            .unwrap()
        };
        assert!(steam_pass());
        let user_copy = matches!(
            legacy,
            "manual" | "external" | "cover" | "new-cover" | "rename"
        );
        if user_copy {
            crate::steam::update_apps(host, |apps| {
                let app = apps.last_mut().unwrap();
                match legacy {
                    "manual" => butterpollo_session::library::hand_over(app, "steam"),
                    "cover" => {
                        app["steam-artwork-client-path"] = json!("old.png");
                        app["image-path"] = json!("mine.png");
                    }
                    "new-cover" => {
                        assert!(app.get("steam-artwork-client-path").is_none());
                        app["image-path"] = json!("new.png");
                    }
                    "rename" => app["name"] = json!("custom"),
                    _ => app["cmd"] = json!("custom.exe"),
                }
                true
            })
            .unwrap();
        }
        let saved_copy = host.app_document.read().unwrap()["apps"][before].clone();
        let export = |complete| {
            apply_catalog(
                host,
                &mut games.clone(),
                complete,
                &settings,
                &Artwork::new(),
            )
            .unwrap()
        };
        let count = host.apps.read().unwrap().len();
        export(false);
        assert_eq!(host.apps.read().unwrap().len(), count);
        let mut running =
            crate::process::RunningApp::with_environment(&desktop, Default::default()).unwrap();
        running.id = host.apps.read().unwrap().last().unwrap().id();
        *host.current_app.lock().unwrap() = Some(running);
        export(true);
        assert_eq!(host.apps.read().unwrap().len(), count);
        host.current_app.lock().unwrap().take();
        let mut after_exit = games.clone();
        if legacy == "replacement" {
            after_exit[0].id = "replacement".into();
        } else {
            after_exit[0].steam_id = None;
        }
        let stopped = || {
            apply_catalog(
                host,
                &mut after_exit.clone(),
                true,
                &settings,
                &Artwork::new(),
            )
            .unwrap()
        };
        stopped();
        assert!(!stopped());
        let saved = host.app_document.read().unwrap().clone();
        let apps = saved["apps"].as_array().unwrap();
        assert_eq!(
            apps.len(),
            before + usize::from(legacy != "dismissed"),
            "{legacy}"
        );
        if matches!(legacy, "edited" | "replacement") {
            assert_eq!(apps.last().unwrap(), &original);
        }
        if user_copy {
            assert_eq!(apps.last().unwrap(), &saved_copy);
        }
        // Both stores honour the link even if Playnite omits the ID later.
        after_exit[0].steam_id = None;
        assert!(!apply_catalog(host, &mut after_exit, true, &settings, &Artwork::new()).unwrap());
        assert!(!steam_pass(), "{legacy}");
        for _ in 0..2 {
            assert!(!export(false));
            assert!(!export(true));
            assert_eq!(*host.app_document.read().unwrap(), saved);
        }
        if legacy == "replacement" {
            // With only the manual tile left, a new exact GUID still matches
            // across ID-less retries. A name alone proves nothing.
            for (id, steam_id, extra) in [
                ("again", Some(21690), 0),
                ("again", None, 0),
                ("other", Some(570), 1),
                ("unidentified", None, 1),
            ] {
                let game = Game {
                    id: id.into(),
                    name: "My edit".into(),
                    steam_id,
                    ..games[0].clone()
                };
                for _ in 0..2 {
                    apply_catalog(host, &mut [game.clone()], true, &settings, &Artwork::new())
                        .unwrap();
                    let doc = host.app_document.read().unwrap();
                    assert_eq!(doc["apps"][before], original);
                    assert_eq!(
                        doc["apps"].as_array().unwrap().len(),
                        before + 1 + extra,
                        "{id}"
                    );
                }
            }
        }
    }
}

#[test]
fn late_alias_steam_dismissal_waits_for_a_complete_export_and_a_stopped_unedited_tile() {
    steam_dismissal_after_exit("none", None);
    steam_dismissal_after_exit("none", Some(570));
}

#[test]
fn late_alias_steam_dismissal_preserves_edits_across_partial_artwork_refreshes() {
    for edit in ["cover", "no-art", "command", "name", "manual"] {
        steam_dismissal_after_exit(edit, Some(570));
        steam_dismissal_after_exit(edit, None);
    }
}

fn steam_dismissal_after_exit(edit: &str, after_exit: Option<u32>) {
    let f = crate::state::test_support::Fixture::new();
    let host = &f.host;
    let desktop = host.apps.read().unwrap()[0].clone();
    let before = host.apps.read().unwrap().len();
    let mut settings = Settings::from_config(&Default::default());
    settings.fullscreen_entry = Some(false);
    crate::steam::update_library(host, |_, document| {
        document["launcher-dismissed"] = json!(["steam:570"]);
        true
    })
    .unwrap();
    let artwork = if edit == "no-art" {
        Artwork::new()
    } else {
        Artwork::from([("legacy".into(), (Some("playnite.png".into()), None))])
    };
    let export = |steam_id, complete| {
        let game = Game {
            id: "legacy".into(),
            name: "Game".into(),
            installed: true,
            plugin_name: "Steam Library".into(),
            steam_id,
            ..Default::default()
        };
        apply_catalog(host, &mut [game], complete, &settings, &artwork).unwrap()
    };
    assert!(export(None, false));
    assert_eq!(host.apps.read().unwrap().len(), before + 1);
    crate::steam::update_apps(host, |apps| {
        let app = apps.last_mut().unwrap();
        match edit {
            "command" => app["cmd"] = json!("mine.exe"),
            "name" => app["name"] = json!("My name"),
            "cover" | "no-art" => app["image-path"] = json!("mine.png"),
            "manual" => butterpollo_session::library::hand_over(app, "playnite"),
            _ => return false,
        }
        true
    })
    .unwrap();
    export(None, false);
    export(Some(570), false);
    assert_eq!(host.apps.read().unwrap().len(), before + 1);
    let mut running =
        crate::process::RunningApp::with_environment(&desktop, Default::default()).unwrap();
    running.id = host.apps.read().unwrap().last().unwrap().id();
    *host.current_app.lock().unwrap() = Some(running);
    export(Some(570), true);
    assert_eq!(host.apps.read().unwrap().len(), before + 1);
    host.current_app.lock().unwrap().take();
    export(after_exit, true);
    assert_eq!(
        host.apps.read().unwrap().len(),
        before + usize::from(edit != "none"),
        "{edit}"
    );
    let saved = host.app_document.read().unwrap().clone();
    for _ in 0..2 {
        assert!(!export(None, false));
        assert!(!export(None, true));
        assert!(!export(Some(570), true));
        assert_eq!(*host.app_document.read().unwrap(), saved);
    }
    let doc = host.app_document.read().unwrap();
    assert_eq!(doc["launcher-dismissed"], json!(["steam:570"]));
    let apps = doc["apps"].as_array().unwrap();
    assert_eq!(apps.len(), before + usize::from(edit != "none"), "{edit}");
    if edit != "none" {
        let app = apps.last().unwrap();
        assert!(app.get("synced-by").is_none());
        match edit {
            "command" => assert_eq!(app["cmd"], "mine.exe"),
            "name" => assert_eq!(app["name"], "My name"),
            "cover" | "no-art" => assert_eq!(app["image-path"], "mine.png"),
            _ => (),
        }
    } else {
        drop(doc);
        let restored = crate::library::restore(host, Some(&["steam:570".into()])).unwrap();
        assert_eq!(restored["restored"], 1);
        assert!(export(Some(570), true));
        assert!(!export(Some(570), true));
    }
}

#[test]
fn late_alias_steam_dismissal_survives_id_less_batches_without_an_import() {
    let f = crate::state::test_support::Fixture::new();
    let host = &f.host;
    let before = host.apps.read().unwrap().len();
    let mut settings = Settings::from_config(&Default::default());
    settings.fullscreen_entry = Some(false);
    crate::steam::update_library(host, |_, document| {
        document["launcher-dismissed"] = json!(["steam:570", "steam:571"]);
        true
    })
    .unwrap();
    let export = |id: &str, steam_id, complete| {
        let game = Game {
            id: id.into(),
            name: "Game".into(),
            installed: true,
            plugin_name: "Steam Library".into(),
            steam_id,
            ..Default::default()
        };
        apply_catalog(host, &mut [game], complete, &settings, &Artwork::new()).unwrap()
    };
    export("legacy", Some(570), true);
    assert!(!export("legacy", None, false));
    export("other", Some(570), true);
    export("keep", Some(571), true);
    let saved = host.app_document.read().unwrap().clone();
    for _ in 0..2 {
        for id in ["legacy", "other"] {
            assert!(!export(id, None, false));
            assert!(!export(id, None, true));
            assert!(!export(id, Some(570), true));
        }
        assert_eq!(host.apps.read().unwrap().len(), before);
        assert_eq!(*host.app_document.read().unwrap(), saved);
    }
    let restored = crate::library::restore(host, Some(&["playnite:other".into()])).unwrap();
    assert_eq!(restored["restored"], 1);
    assert!(!export("keep", None, false));
    assert!(export("legacy", None, false));
    export("legacy", Some(570), true);
    assert!(!export("legacy", Some(570), true));
    assert_eq!(host.apps.read().unwrap().len(), before + 1);
}

#[test]
fn late_alias_renamed_legacy_epic_tile_survives_repeated_store_syncs_without_a_copy() {
    use butterpollo_session::library;
    let _catalog = catalog_test();
    *CATALOG.lock().unwrap() = Catalog::default();
    let epic = library::epic(include_bytes!(
        "../../../../core/session/src/library/fixtures/epic.item"
    ))
    .unwrap()
    .unwrap();
    let installed = Game {
        id: "old".into(),
        name: epic.name.clone(),
        plugin_name: "Epic Library".into(),
        installed: true,
        ..Default::default()
    };
    let games = [
        installed.clone(),
        Game {
            id: "uninstalled".into(),
            installed: false,
            ..installed
        },
    ];
    let manual = json!({"name":"My title","cmd":"hand-edited.exe","playnite-id":"OLD","playnite-managed":"manual"});
    let mut apps = vec![manual.clone()];
    let mut doc = json!({});
    let import = |apps: &mut Vec<Value>, doc: &mut Value| {
        let records = std::slice::from_ref(&epic);
        let read = [library::Source::Epic];
        let (keys, _) = crate::library::epic_exclusions(doc, apps, records, &read);
        library::reconcile_with_playnite(apps, records, &Default::default(), &read, &keys, false)
            .added
    };
    let export = |apps: &mut Vec<Value>, mode| {
        playnite::reconcile(
            apps,
            &games,
            &Settings::from_config(&Default::default()),
            0,
            &Artwork::new(),
            mode,
            &[],
        )
    };
    assert_eq!(import(&mut apps, &mut doc), 1);
    assert!(export(&mut apps, playnite::SyncMode::Full));
    assert_eq!(apps.as_slice(), std::slice::from_ref(&manual));
    *CATALOG.lock().unwrap() = Catalog {
        can_prune: true,
        games: games.to_vec(),
        ..Default::default()
    };
    let mut passes = Vec::new();
    for _ in 0..2 {
        for mode in [playnite::SyncMode::AddOnly, playnite::SyncMode::Full] {
            passes.push((import(&mut apps, &mut doc), export(&mut apps, mode)));
        }
    }
    CATALOG.lock().unwrap().games.push(Game {
        id: "another".into(),
        ..games[0].clone()
    });
    let ambiguous = import(&mut apps.clone(), &mut doc);
    *CATALOG.lock().unwrap() = Catalog::default();
    assert_eq!(passes, [(0, false); 4]);
    assert_eq!(
        ambiguous, 1,
        "two different GUIDs share the same Epic title"
    );
    assert_eq!(apps, [manual]);
    assert_eq!(doc, json!({}));
}

#[test]
fn late_alias_uninstall_without_artwork_keeps_only_the_edited_copy() {
    let f = crate::state::test_support::Fixture::new();
    let host = &f.host;
    let before = host.apps.read().unwrap().len();
    let mut settings = Settings::from_config(&Default::default());
    settings.fullscreen_entry = Some(false);
    settings.remove_uninstalled = true;
    let export = |installed, complete| {
        let mut games = ["edited", "plain"].map(|id| Game {
            id: id.into(),
            name: id.into(),
            installed,
            ..Default::default()
        });
        apply_catalog(host, &mut games, complete, &settings, &Artwork::new()).unwrap()
    };
    assert!(export(true, true));
    crate::steam::update_apps(host, |apps| {
        let app = apps
            .iter_mut()
            .find(|app| app["playnite-id"] == "edited")
            .unwrap();
        app["image-path"] = json!("mine.png");
        true
    })
    .unwrap();
    export(false, false);
    assert_eq!(host.apps.read().unwrap().len(), before + 2);
    assert!(export(false, true));
    let saved = host.app_document.read().unwrap().clone();
    assert_eq!(saved["apps"].as_array().unwrap().len(), before + 1);
    let kept = &saved["apps"][before];
    assert_eq!(kept["image-path"], "mine.png");
    assert!(kept.get("synced-by").is_none());
    for complete in [true, false, true] {
        assert!(!export(false, complete));
        assert_eq!(*host.app_document.read().unwrap(), saved);
    }
}

#[test]
fn late_alias_an_epic_removal_binds_only_the_installed_guid() {
    let f = crate::state::test_support::Fixture::new();
    let host = &f.host;
    let before = host.apps.read().unwrap().len();
    let mut settings = Settings::from_config(&Default::default());
    settings.fullscreen_entry = Some(false);
    crate::steam::update_library(host, |_, doc| {
        crate::library::dismiss(
            doc,
            &[json!({"launcher-source":"epic","launcher-id":"ns:a:old","name":"Twin"})],
        );
        true
    })
    .unwrap();
    let export = |complete| {
        let mut games = ["original", "other"].map(|id| Game {
            id: id.into(),
            name: "Twin".into(),
            plugin_name: "Epic".into(),
            installed: id == "original",
            ..Default::default()
        });
        apply_catalog(host, &mut games, complete, &settings, &Artwork::new()).unwrap()
    };
    export(true);
    assert_eq!(host.apps.read().unwrap().len(), before);
    let saved = host.app_document.read().unwrap().clone();
    assert_eq!(
        saved["playnite-dismissed-epic"]["epic:ns:a:old"]["playnite"],
        "playnite:original"
    );
    for complete in [false, true, false, true] {
        assert!(!export(complete));
        assert_eq!(*host.app_document.read().unwrap(), saved);
    }
}

#[test]
fn late_alias_an_epic_removal_follows_the_installation_never_its_namesake() {
    use butterpollo_session::library;
    let _catalog = catalog_test();
    *CATALOG.lock().unwrap() = Catalog::default();
    let mut epic = library::epic(include_bytes!(
        "../../../../core/session/src/library/fixtures/epic.item"
    ))
    .unwrap()
    .unwrap();
    epic.id = "ns:a:old".into();
    let game = Game {
        id: "original".into(),
        name: epic.name.clone(),
        plugin_name: "Epic".into(),
        installed: true,
        ..Default::default()
    };
    let mut settings = Settings::from_config(&Default::default());
    settings.fullscreen_entry = Some(false);
    for store_first in [true, false] {
        let f = crate::state::test_support::Fixture::new();
        let host = &f.host;
        let before = host.apps.read().unwrap().len();
        let import = |record: &library::Game| {
            crate::steam::update_library(host, |apps, doc| {
                let read = [library::Source::Epic];
                let records = std::slice::from_ref(record);
                let (keys, resolved) = crate::library::epic_exclusions(doc, apps, records, &read);
                library::reconcile_with_playnite(
                    apps,
                    records,
                    &Default::default(),
                    &read,
                    &keys,
                    false,
                )
                .changed()
                    || resolved
            })
            .unwrap()
        };
        let export = |complete| {
            apply_catalog(
                host,
                &mut [game.clone()],
                complete,
                &settings,
                &Artwork::new(),
            )
            .unwrap()
        };
        crate::steam::update_library(host, |_, doc| {
            doc["launcher-dismissed"] = json!(["playnite:original"]);
            true
        })
        .unwrap();
        assert!(export(true));
        assert!(import(&epic));
        let mut replacement = epic.clone();
        replacement.id = "ns:a:new".into();
        assert!(!import(&replacement));
        assert_eq!(host.apps.read().unwrap().len(), before);
        replacement.id = "ns:b:new".into();
        assert!(import(&replacement));
        let saved = host.app_document.read().unwrap().clone();
        assert_eq!(saved["apps"][before]["launcher-id"], "ns:b:new");
        for complete in [false, true, false, true] {
            if store_first {
                assert!(!import(&replacement));
            }
            assert!(!export(complete));
            if !store_first {
                assert!(!import(&replacement));
            }
            assert_eq!(*host.app_document.read().unwrap(), saved);
        }
    }
}
