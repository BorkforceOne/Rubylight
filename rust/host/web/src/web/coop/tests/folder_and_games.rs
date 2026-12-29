//! Nucleus Co-op folder validation, service availability, per-game status, and token isolation tests.
use super::*;

#[tokio::test]
async fn the_folder_stays_while_a_session_runs_from_it() {
    let c = coop();
    let body = value(
        request(
            &c.f,
            "POST",
            "/api/coop/folder",
            json!({"path": r"D:\Nucleus"}),
        )
        .await,
        StatusCode::CONFLICT,
    )
    .await;
    assert_eq!(
        body["error"],
        "The co-op helper is running Portal 2: end that session first, then choose the folder"
    );
    assert_eq!(kept(&c.f), "");
    assert!(c.pc.put_back.lock().unwrap().is_empty());
}

#[tokio::test]
async fn another_release_kept_runs_the_earlier_install_with_a_notice_and_is_never_chosen() {
    let f = Fixture::new();
    let pc = Arc::new(fake::Pc::installed());
    let why = r"The co-op helper in D:\Old isn't version 2.4.2: download 2.4.2 from its release page and choose its folder";
    let notice = format!(
        r"{why}. Until then Rubylight runs the co-op helper 2.4.2 an earlier Rubylight installed, in C:\Nucleus"
    );
    *pc.instead.lock().unwrap() = Some((
        Unusable {
            problem: Problem::Version,
            message: why.into(),
        },
        notice.clone(),
    ));
    f.host.nucleus.use_pc(pc.clone());
    // Kept by an earlier Rubylight: the earlier install runs, and says why.
    kept_by_hand(&f, r"D:\Old");
    let install = panel(&f).await["install"].clone();
    assert_eq!(install["state"], "configured");
    assert_eq!(install["path"], r"C:\Nucleus");
    assert_eq!(install["chosen"], r"D:\Old");
    assert_eq!(install["notice"], notice);
    // Chosen in the console: refused, as without the earlier install.
    let body = value(
        request(&f, "POST", "/api/coop/folder", json!({"path": r"D:\Other"})).await,
        StatusCode::BAD_REQUEST,
    )
    .await;
    assert_eq!(body["error"], why);
    assert_eq!(kept(&f), r"D:\Old");
}

#[tokio::test]
async fn a_refused_folder_is_never_kept_and_says_why() {
    let f = Fixture::new();
    let pc = Arc::new(fake::Pc::installed());
    f.host.nucleus.use_pc(pc.clone());
    for (problem, why) in [
        (
            Problem::Missing,
            r"D:\Downloads doesn't hold the co-op helper",
        ),
        (
            Problem::Version,
            r"The co-op helper in D:\Downloads isn't version 2.4.2",
        ),
        (
            Problem::Untrusted,
            r"Rubylight doesn't run the co-op helper from D:\Downloads",
        ),
    ] {
        pc.unusable.lock().unwrap().insert(
            r"D:\Downloads".into(),
            Unusable {
                problem,
                message: why.into(),
            },
        );
        let body = value(
            request(
                &f,
                "POST",
                "/api/coop/folder",
                json!({"path": r"D:\Downloads"}),
            )
            .await,
            StatusCode::BAD_REQUEST,
        )
        .await;
        assert_eq!(body["error"], why);
        // The earlier install still runs; nothing was saved.
        assert_eq!(kept(&f), "");
        assert_eq!(panel(&f).await["install"]["state"], "installed");
    }
    value(
        request(&f, "POST", "/api/coop/folder", json!({})).await,
        StatusCode::BAD_REQUEST,
    )
    .await;
}

#[tokio::test]
async fn a_kept_folder_nucleus_cant_run_from_shows_and_refuses_open() {
    let f = Fixture::new();
    let pc = Arc::new(fake::Pc::installed());
    let why = r"The co-op helper in D:\Old isn't version 2.4.2: download 2.4.2 from its release page and choose its folder";
    pc.unusable.lock().unwrap().insert(
        r"D:\Old".into(),
        Unusable {
            problem: Problem::Version,
            message: why.into(),
        },
    );
    f.host.nucleus.use_pc(pc.clone());
    // Set where the console doesn't check it, or replaced since.
    kept_by_hand(&f, r"D:\Old");
    let body = panel(&f).await;
    assert_eq!(body["install"]["state"], "failed");
    assert_eq!(body["install"]["problem"], "version");
    assert_eq!(body["install"]["error"], why);
    assert_eq!(body["install"]["chosen"], r"D:\Old");
    // The earlier install doesn't stand in for it.
    assert_eq!(body["install"]["path"], Value::Null);
    let refused = value(
        request(&f, "POST", "/api/coop/open", json!({})).await,
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    assert_eq!(
        refused["error"],
        format!("The co-op helper is not ready: {why}")
    );
    assert_eq!(pc.opened.load(std::sync::atomic::Ordering::Relaxed), 0);
}

#[tokio::test]
async fn open_answers_503_when_the_folder_could_not_be_checked() {
    let f = Fixture::new();
    let pc = Arc::new(fake::Pc::installed());
    let why = r"reading the owner of C:\Nucleus: access denied";
    *pc.installed_error.lock().unwrap() = Some(why.into());
    f.host.nucleus.use_pc(pc.clone());
    let body = value(
        request(&f, "POST", "/api/coop/open", json!({})).await,
        StatusCode::SERVICE_UNAVAILABLE,
    )
    .await;
    assert_eq!(
        body["error"],
        format!("The co-op helper is not ready: {why}")
    );
    assert_eq!(pc.opened.load(std::sync::atomic::Ordering::Relaxed), 0);
    let body = panel(&f).await;
    assert_eq!(body["install"]["state"], "failed");
    assert_eq!(body["install"]["problem"], Value::Null);
}

#[tokio::test]
async fn choosing_a_folder_and_open_are_refused_without_the_service() {
    let f = Fixture::new();
    let pc = Arc::new(fake::Pc::installed());
    let why = "Co-op sessions need the host to run as the Rubylight Windows service, which starts the co-op helper as the signed-in user";
    *pc.unavailable.lock().unwrap() = Some(why.into());
    f.host.nucleus.use_pc(pc.clone());
    for (path, body) in [
        ("/api/coop/open", json!({})),
        ("/api/coop/folder", json!({"path": r"D:\Nucleus"})),
    ] {
        let body = value(
            request(&f, "POST", path, body).await,
            StatusCode::SERVICE_UNAVAILABLE,
        )
        .await;
        assert_eq!(body["error"], why, "{path}");
    }
    assert_eq!(pc.opened.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert_eq!(kept(&f), "");
    // With the service it opens.
    *pc.unavailable.lock().unwrap() = None;
    value(
        request(&f, "POST", "/api/coop/open", json!({})).await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(pc.opened.load(std::sync::atomic::Ordering::Relaxed), 1);
    let body = value(
        request(&f, "GET", "/api/coop", Value::Null).await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(body["opened"], true);
    // Opening it again is refused; Close closes the one the console opened.
    value(
        request(&f, "POST", "/api/coop/open", json!({})).await,
        StatusCode::CONFLICT,
    )
    .await;
    let body = value(
        request(&f, "POST", "/api/coop/close", json!({})).await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(body, json!({"closed": true}));
    assert!(!pc.window().open.load(std::sync::atomic::Ordering::Relaxed));
    let body = value(
        request(&f, "GET", "/api/coop", Value::Null).await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(body["opened"], false);
}

#[tokio::test]
async fn each_game_with_an_exe_shows_its_coop_status() {
    let f = Fixture::new();
    let puzzle = f.host.directory.join("Puzzle.exe");
    let pc = Arc::new(fake::Pc::installed());
    f.host.nucleus.use_pc(pc.clone());
    let app = |name: &str, cmd: &str, uuid: &str| App {
        name: name.into(),
        cmd: cmd.into(),
        working_dir: String::new(),
        prep: Vec::new(),
        computed_id: None,
        aliases: Vec::new(),
        extra: [("uuid".to_string(), json!(uuid))].into_iter().collect(),
    };
    *f.host.apps.write().unwrap() = vec![
        app("Desktop", "", "desktop"),
        app("Portal 2", &format!("\"{}\"", fake::EXE), "portal"),
        app("Puzzle", &format!("\"{}\"", puzzle.display()), "puzzle"),
        app(
            "Counter-Strike 2",
            "cmd /c start \"\" steam://rungameid/730",
            "cs2",
        ),
        app(
            "Portal",
            r#""C:\Program Files (x86)\Steam\steam.exe" -applaunch 400"#,
            "portal1",
        ),
    ];
    let dir = std::env::temp_dir().join(format!("coop-runs-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let (ice, fort) = (dir.join("Ice.exe"), dir.join("Fort.exe"));
    std::fs::write(&ice, b"").unwrap();
    std::fs::write(&fort, b"").unwrap();
    pc.needs.lock().unwrap().insert(
        fort.to_string_lossy().into_owned(),
        butterpollo_session::nucleus::elevation::Need::Administrator(
            butterpollo_session::nucleus::elevation::Why::Manifest,
        ),
    );
    f.host.apps.write().unwrap().extend([
        app("Ice", &format!("\"{}\"", ice.display()), "ice"),
        app("Fort", &format!("\"{}\"", fort.display()), "fort"),
    ]);
    let body = value(
        request(&f, "GET", "/api/coop", Value::Null).await,
        StatusCode::OK,
    )
    .await;
    let no_handler = |name: &str| {
        format!("No co-op handler for {name}.exe: add one in the co-op helper's handler hub")
    };
    assert_eq!(
        body["games"],
        json!([
            {"app": "portal", "name": "Portal 2", "status": "ready", "reason": null,
             "split_screen": {"working_dir": r"C:\Nucleus", "cmd": r#""C:\Nucleus\NucleusCoop.exe" "Portal 2""#},
             "handler": "Portal 2", "players": 2, "runs": null, "entry": "Portal 2 (Co-op)"},
            // Without a handler, as a background launch would answer.
            {"app": "puzzle", "name": "Puzzle", "status": "refused",
             "reason": format!("{} is not on this PC: set the app's command to the game's .exe", puzzle.display()),
             "handler": null, "players": null, "runs": null, "entry": "Puzzle (Co-op)"},
            {"app": "cs2", "name": "Counter-Strike 2", "status": "launcher", "reason": null,
             "handler": null, "players": null, "runs": null, "entry": "Counter-Strike 2 (Co-op)"},
            {"app": "portal1", "name": "Portal", "status": "launcher", "reason": null,
             "handler": null, "players": null, "runs": null, "entry": "Portal (Co-op)"},
            // Rubylight's own handler: as the user, or elevated as the
            // game asks.
            {"app": "ice", "name": "Ice", "status": "no_handler", "reason": no_handler("Ice"),
             "handler": null, "players": null, "runs": "user", "entry": "Ice (Co-op)"},
            {"app": "fort", "name": "Fort", "status": "no_handler", "reason": no_handler("Fort"),
             "handler": null, "players": null, "runs": "elevated", "entry": "Fort (Co-op)"},
        ])
    );
    assert_eq!(body["catalog_error"], Value::Null);
    assert_eq!(body["elevates"], true);
    // On an account Windows doesn't elevate: the hub handler's game says
    // so before a launch, in the launch's words; ours as the user stays.
    *pc.account.lock().unwrap() = Account::Standard;
    f.host.nucleus.use_pc(pc.clone());
    let body = value(
        request(&f, "GET", "/api/coop", Value::Null).await,
        StatusCode::OK,
    )
    .await;
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(body["elevates"], false);
    assert!(body["games"][0].get("split_screen").is_none());
    assert_eq!(body["admin_protection"], false);
    // Open Nucleus Co-op on this PC says why before it is pressed.
    #[cfg(target_os = "linux")]
    assert_eq!(
        body["open_refusal"],
        "Nucleus Co-op needs Windows and is not available on Linux"
    );
    #[cfg(windows)]
    assert_eq!(
        body["open_refusal"],
        "The co-op helper needs administrator rights, and Windows doesn't give this account any: sign in to Windows on this PC as an administrator"
    );
    let games = body["games"].as_array().unwrap();
    assert_eq!(
        (&games[0]["status"], &games[0]["reason"]),
        (
            &json!("ready"),
            &json!(format!(
                "The co-op helper needs administrator rights for a hub handler, and {}",
                elevation::STANDARD
            ))
        )
    );
    assert_eq!(
        (&games[4]["status"], &games[4]["reason"], &games[4]["runs"]),
        (
            &json!("no_handler"),
            &json!(no_handler("Ice")),
            &json!("user")
        )
    );
    assert_eq!(games[5]["status"], "refused");
    assert!(
        games[5]["reason"]
            .as_str()
            .unwrap()
            .ends_with(elevation::STANDARD),
        "{}",
        games[5]
    );
    // An administrator under Windows' Administrator protection is told
    // what can't run and what still does, never to turn it off.
    *pc.account.lock().unwrap() = Account::Protected;
    f.host.nucleus.use_pc(pc.clone());
    let body = value(
        request(&f, "GET", "/api/coop", Value::Null).await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(body["elevates"], false);
    assert!(body["games"][0].get("split_screen").is_none());
    assert_eq!(body["admin_protection"], true);
    #[cfg(target_os = "linux")]
    assert_eq!(
        body["open_refusal"],
        "Nucleus Co-op needs Windows and is not available on Linux"
    );
    #[cfg(windows)]
    assert_eq!(
        body["open_refusal"],
        "The co-op helper needs administrator rights, and Windows' Administrator protection keeps them from Rubylight, so the co-op helper can't open on this PC; games Rubylight adds itself still stream if they need no administrator rights"
    );
    assert_eq!(
        body["games"][0]["reason"],
        "The co-op helper needs administrator rights for a hub handler, and Windows' Administrator protection keeps them from Rubylight, so the co-op helper can't run this game on this PC; games Rubylight adds itself still stream if they need no administrator rights"
    );
    // Before Nucleus Co-op is set up nothing is known yet.
    *pc.installed.lock().unwrap() = None;
    let body = value(
        request(&f, "GET", "/api/coop", Value::Null).await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(body["games"][0]["status"], "unknown");
    assert_eq!(body["games"][1]["status"], "unknown");
}

#[test]
fn split_screen_accepts_only_literal_arguments_and_folders() {
    use super::super::split_screen;
    use butterpollo_stream::nucleus::Install;

    let folder = Install::Configured(r"C:\Program Files\Helper".into());
    for guid in ["", " ", "..", r"..\other", "-option"] {
        assert!(split_screen(&folder, guid).is_none(), "{guid:?}");
    }
    for text in ["a\nb", "a\"b", "a&b", "%TEMP%", "$(Path)", "!var!", "a|b"] {
        let path = Install::Configured(format!(r"C:\{text}").into());
        assert!(split_screen(&path, "Game").is_none(), "{text:?}");
        assert!(split_screen(&folder, text).is_none(), "{text:?}");
    }
    assert!(split_screen(&Install::Missing, "Game").is_none());
}

#[tokio::test]
async fn a_second_app_of_the_same_name_is_not_ready_as_the_library_lists_one_entry() {
    let f = Fixture::new();
    let pc = Arc::new(fake::Pc::installed());
    f.host.nucleus.use_pc(pc.clone());
    let app = |uuid: &str| App {
        name: "Portal 2".into(),
        cmd: format!("\"{}\"", fake::EXE),
        working_dir: String::new(),
        prep: Vec::new(),
        computed_id: None,
        aliases: Vec::new(),
        extra: [("uuid".to_string(), json!(uuid))].into_iter().collect(),
    };
    let apps = vec![app("first"), app("second")];
    kept_by_hand(&f, r"C:\Program Files\Helper");
    pc.catalog.lock().unwrap().handlers[0].name = "Another display name".into();
    *f.host.apps.write().unwrap() = apps.clone();
    assert_eq!(f.host.nucleus.entries(&apps, "").len(), 1);
    let body = value(
        request(&f, "GET", "/api/coop", Value::Null).await,
        StatusCode::OK,
    )
    .await;
    assert_eq!(body["games"][0]["status"], "ready");
    assert_eq!(body["games"][0]["handler"], "Another display name");
    let draft = &body["games"][0]["split_screen"];
    assert_eq!(draft["working_dir"], r"C:\Program Files\Helper");
    let cmd = draft["cmd"].as_str().unwrap();
    use butterpollo_win_io::process;
    assert_eq!(
        process::command_target(cmd),
        r"C:\Program Files\Helper\NucleusCoop.exe"
    );
    assert_eq!(process::command_arguments(cmd), r#""Portal 2""#);
    #[cfg(windows)]
    assert_eq!(process::shell_command(cmd), cmd);
    assert_eq!(body["games"][1]["status"], "taken");
    assert!(body["games"][1].get("split_screen").is_none());
    assert_eq!(
        body["games"][1]["reason"],
        "Another app already lists as \"Portal 2 (Co-op)\", so the library can't show this one: rename one of them"
    );
}

#[test]
fn api_tokens_cannot_reach_the_coop_panel() {
    assert!(
        !crate::web::token_catalog()
            .iter()
            .any(|scope| scope.path.contains("coop"))
    );
}

#[tokio::test]
async fn steam_and_launcher_apps_prefill_split_screen_from_install_dir() {
    let f = Fixture::new();
    let pc = Arc::new(fake::Pc::installed());
    f.host.nucleus.use_pc(pc.clone());
    kept_by_hand(&f, r"C:\Program Files\Helper");
    let portal_dir = fake::EXE
        .rsplit_once(['\\', '/'])
        .map(|(dir, _)| dir)
        .unwrap();
    let launcher_app = |name: &str, cmd: &str, uuid: &str, key: &str, dir: &str| App {
        name: name.into(),
        cmd: cmd.into(),
        working_dir: String::new(),
        prep: Vec::new(),
        computed_id: None,
        aliases: Vec::new(),
        extra: [
            ("uuid".to_string(), json!(uuid)),
            (key.to_string(), json!(dir)),
        ]
        .into_iter()
        .collect(),
    };
    *f.host.apps.write().unwrap() = vec![
        launcher_app(
            "Portal 2",
            "cmd /c start \"\" steam://rungameid/620",
            "steam-portal",
            "steam-install-dir",
            portal_dir,
        ),
        launcher_app(
            "Portal 2 GOG",
            "cmd /c start \"\" goggalaxy://openGameView/1",
            "gog-portal",
            "launcher-install-dir",
            portal_dir,
        ),
        launcher_app(
            "Other Steam Game",
            "cmd /c start \"\" steam://rungameid/999",
            "steam-other",
            "steam-install-dir",
            r"D:\SteamLibrary\steamapps\common\Other",
        ),
    ];
    let body = value(
        request(&f, "GET", "/api/coop", Value::Null).await,
        StatusCode::OK,
    )
    .await;
    let games = body["games"].as_array().unwrap();
    assert_eq!(games.len(), 3);
    for idx in [0, 1] {
        assert_eq!(games[idx]["status"], "launcher");
        assert_eq!(
            games[idx]["split_screen"],
            json!({
                "working_dir": r"C:\Program Files\Helper",
                "cmd": r#""C:\Program Files\Helper\NucleusCoop.exe" "Portal 2""#,
            })
        );
    }
    assert_eq!(games[2]["status"], "launcher");
    assert!(games[2].get("split_screen").is_none());

    // Without elevation, launcher entries do not offer a split-screen draft either.
    *pc.account.lock().unwrap() = Account::Standard;
    f.host.nucleus.use_pc(pc.clone());
    let body = value(
        request(&f, "GET", "/api/coop", Value::Null).await,
        StatusCode::OK,
    )
    .await;
    for game in body["games"].as_array().unwrap() {
        assert!(game.get("split_screen").is_none(), "{game}");
    }
}
