//! Which running programs are a launched game, and which of them quitting the app closes.

use super::super::*;
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
};

/// A folder of its own for the programs of one test, which end with it.
struct Folder {
    path: PathBuf,
    programs: Vec<Child>,
}
impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("rubylight-game-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self {
            path,
            programs: vec![],
        }
    }
    /// A program that runs for half a minute, copied here as `name`.
    fn program(&self, name: &str) -> PathBuf {
        let program = self.path.join(name);
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        #[cfg(windows)]
        {
            let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
            let ping = std::path::Path::new(&root).join(r"System32\PING.EXE");
            std::fs::copy(ping, &program).unwrap();
        }
        // By `cp`: a copy this process wrote could still be open in a program another test
        // starts right then, and Linux refuses to run a file open for writing.
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        assert!(
            Command::new("cp")
                .args(["-L", "/bin/sleep"])
                .arg(&program)
                .status()
                .unwrap()
                .success()
        );
        // macOS ends a copy of its own programs that still has Apple's signature.
        #[cfg(target_os = "macos")]
        assert!(
            Command::new("codesign")
                .args(["--force", "--sign", "-"])
                .arg(&program)
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        );
        program
    }
    /// Start `program` as a store does: outside everything the app owns. Its id.
    fn start(&mut self, program: &std::path::Path) -> u32 {
        let mut command = Command::new(program);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.args(ARGUMENTS).creation_flags(0x0800_0000);
        }
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        command.arg("30");
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = child.id();
        self.programs.push(child);
        // Immediately after spawn, /proc can still show the test runner's image.
        // Wait for the fixture itself before testing how the host identifies it.
        #[cfg(target_os = "linux")]
        {
            let expected = program.canonicalize().unwrap();
            let image = format!("/proc/{pid}/exe");
            let until = std::time::Instant::now() + Duration::from_secs(2);
            while std::fs::read_link(&image).ok().as_deref() != Some(expected.as_path()) {
                assert!(
                    std::time::Instant::now() < until,
                    "{image} never showed {expected:?}"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        pid
    }
    fn ends_within(&mut self, pid: u32, wait: Duration) -> bool {
        let child = self.programs.iter_mut().find(|p| p.id() == pid).unwrap();
        let until = std::time::Instant::now() + wait;
        while child.try_wait().unwrap().is_none() {
            if std::time::Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        for program in &mut self.programs {
            let _ = program.kill();
            let _ = program.wait();
        }
        let _ = std::fs::remove_dir_all(&self.path);
    }
}
#[cfg(windows)]
const ARGUMENTS: [&str; 3] = ["-n", "30", "127.0.0.1"];

/// A local Playnite entry may have no install directory. Quit only the new instance
/// of the selected file, even if another game runs beside it.
#[test]
fn playnite_quit_closes_only_the_selected_game() {
    for (id, shared, library) in [
        ("sample", false, false),
        ("", false, false),
        ("sample", true, false),
        ("sample", true, true),
    ] {
        let mut folder = Folder::new();
        let game = folder.program("Selected game.exe");
        let other = folder.program("Other.exe");
        let old = folder.start(&game);
        let baseline = session_processes().unwrap();
        let selected = folder.start(&game);
        let neighbor = folder.start(&other);
        let exe = butterpollo_win_io::process::image_path(selected).unwrap();
        let dir = if shared {
            folder.path.to_str().unwrap()
        } else {
            ""
        };
        let line = serde_json::json!({"type":"status","status":{
            "name":"gameStarted","id":"sample","installDir":dir,"exe":format!(r#""{exe}""#)
        }});
        let mut app = RunningApp::with_environment(&App::desktop(), BTreeMap::new()).unwrap();
        app.playnite = Some(crate::playnite::Launch::from_game_started(
            id,
            &line.to_string(),
            library,
            baseline,
        ));
        app.exit_timeout = Duration::ZERO;
        app.stop();
        assert!(folder.ends_within(selected, Duration::from_secs(5)));
        for pid in [old, neighbor] {
            assert!(!folder.ends_within(pid, Duration::from_millis(150)));
        }
    }
}

#[test]
fn playnite_quit_does_not_replace_a_missing_target_with_a_new_neighbor() {
    let mut folder = Folder::new();
    let game = folder.program("Running game.exe");
    let other = folder.program("Other.exe");
    let old = folder.start(&game);
    let baseline = session_processes().unwrap();
    let neighbor = folder.start(&other);
    let line = serde_json::json!({"type":"status","status":{
        "name":"gameStarted","id":"sample","installDir":folder.path,"exe":game
    }});
    let launch =
        crate::playnite::Launch::from_game_started("sample", &line.to_string(), false, baseline);
    let audio = launch
        .audio_processes(&session_processes().unwrap())
        .unwrap();
    launch.stop(Duration::ZERO);
    for pid in [old, neighbor] {
        assert!(!folder.ends_within(pid, Duration::from_millis(150)));
    }
    assert!(audio.is_empty());
}

#[test]
fn desktop_quit_leaves_a_manually_opened_game_alone() {
    let mut app = RunningApp::with_environment(&App::desktop(), BTreeMap::new()).unwrap();
    let mut folder = Folder::new();
    let program = folder.program("Manual.exe");
    let pid = folder.start(&program);
    assert!(
        app.observe_foreground(pid, program.to_str().unwrap())
            .is_none()
    );
    app.stop();
    assert!(!folder.ends_within(pid, Duration::from_millis(150)));
}

/// A game its store started after the last look is closed with the app. An app whose game
/// ended by itself closes nothing that has just started.
#[test]
fn quitting_closes_a_store_game_that_appeared_since_the_last_look() {
    for ended in [false, true] {
        let mut folder = Folder::new();
        let program = folder.program("game.exe");
        let mut app = RunningApp::with_environment(&App::desktop(), BTreeMap::new()).unwrap();
        // Nothing is asked to close here but what runs from this test's own folder.
        let pid = folder.start(&program);
        let path = butterpollo_win_io::process::image_path(pid).unwrap();
        let (own, _) = path.rsplit_once(['/', '\\']).unwrap();
        assert!(own.contains("rubylight-game-"), "{path}");
        app.track_steam(own);
        app.exit_timeout = Duration::ZERO;
        if ended {
            app.leave_foreign_running();
        }
        app.stop();
        if ended {
            assert!(!folder.ends_within(pid, Duration::from_millis(300)));
        } else {
            assert!(folder.ends_within(pid, Duration::from_secs(5)));
        }
    }
}

#[test]
fn quitting_a_numeric_steam_id_closes_only_the_new_game_after_the_command_exits() {
    let mut folder = Folder::new();
    let program = folder.program("steamapps/common/Sample/game.exe");
    let launcher = folder.program("steamapps/common/Sample/steam.exe");
    let beside = folder.program("steamapps/common/Sibling/game.exe");
    let old = folder.start(&program);
    let path = butterpollo_win_io::process::image_path(old).unwrap();
    let (own, _) = path.rsplit_once(['/', '\\']).unwrap();
    assert!(own.contains("rubylight-game-"), "{path}");
    // The command only asks the store to start the game. Simulate the handoff without Steam.
    let app: App = serde_json::from_value(serde_json::json!({
        "name": "Game", "cmd": "exit 0", "steam-id": 570, "steam-install-dir": own,
        "elevated": butterpollo_win_io::process::user_environment().is_err()
    }))
    .unwrap();
    let mut running = RunningApp::with_environment(&app, BTreeMap::new()).unwrap();
    running.exit_timeout = Duration::ZERO;
    running
        .child
        .as_ref()
        .unwrap()
        .wait(Duration::from_secs(5))
        .unwrap();
    let steam = folder.start(&launcher);
    let sibling = folder.start(&beside);
    let game = folder.start(&program);
    running.stop();
    assert!(folder.ends_within(game, Duration::from_secs(5)));
    assert!(!folder.ends_within(old, Duration::ZERO));
    assert!(!folder.ends_within(steam, Duration::ZERO));
    assert!(!folder.ends_within(sibling, Duration::ZERO));
}

#[test]
fn numeric_steam_tracking_requires_one_game_in_the_saved_library() {
    let root = std::env::temp_dir();
    let game = root.join("steamapps/common/Sample");
    let mut app = App::desktop();
    app.extra
        .insert("steam-install-dir".into(), serde_json::json!(game));
    app.extra
        .insert("steam-library-path".into(), serde_json::json!(root));
    assert!(numeric_steam_folder(&app, game.to_str().unwrap()));
    for path in [
        root.ancestors().last().unwrap().to_owned(),
        root.join("Games"),
        root.join("steamapps/common"),
        root.join("steamapps/common/.."),
        root.join("Other/steamapps/common/Sample"),
        game.join("bin"),
    ] {
        assert!(
            !numeric_steam_folder(&app, path.to_str().unwrap()),
            "{path:?}"
        );
    }
}

#[test]
fn quitting_a_numeric_steam_id_never_owns_the_common_folder() {
    let mut folder = Folder::new();
    let beside = folder.program("steamapps/common/Sibling/game.exe");
    let app: App = serde_json::from_value(serde_json::json!({
        "name": "Game", "cmd": "exit 0", "steam-id": 570,
        "steam-install-dir": folder.path.join("steamapps/common"),
        "elevated": butterpollo_win_io::process::user_environment().is_err()
    }))
    .unwrap();
    let mut running = RunningApp::with_environment(&app, BTreeMap::new()).unwrap();
    running.exit_timeout = Duration::ZERO;
    let sibling = folder.start(&beside);
    running.stop();
    assert!(!folder.ends_within(sibling, Duration::from_millis(300)));
}

/// A ROM is installed in its emulator's folder, where other programs may live too.
#[cfg(windows)]
#[test]
fn a_rom_is_its_emulator_and_never_the_programs_beside_it() {
    check_emulator(true);
    check_emulator(false);
}

#[cfg(windows)]
fn check_emulator(has_folder: bool) {
    use butterpollo_session::library::{Game, Launch, Selection, Source, import};
    let mut folder = Folder::new();
    let (emulator, beside) = (folder.program("emulator.exe"), folder.program("beside.exe"));
    let game = Game::new(
        Source::Rom,
        "profile:rom".into(),
        "Rom".into(),
        &folder.path,
        Some(Launch::Program {
            program: emulator.to_string_lossy().into_owned(),
            arguments: ARGUMENTS.join(" "),
        }),
    );
    let selected = Selection {
        source: Source::Rom,
        id: game.id.clone(),
    };
    let mut apps = vec![];
    import(&mut apps, &[game], &[selected]);
    let mut app: App = serde_json::from_value(apps.remove(0)).unwrap();
    if !has_folder {
        app.extra.remove("launcher-install-dir");
    }
    let elevated = butterpollo_win_io::process::user_environment().is_err();
    app.extra.insert("elevated".into(), elevated.into());
    let mut running = RunningApp::with_environment(&app, BTreeMap::new()).unwrap();
    running.exit_timeout = Duration::ZERO;
    let other = folder.start(&beside);

    running.steam_check = std::time::Instant::now() - Duration::from_secs(2);
    let processes = session_processes().unwrap();
    assert!(processes.iter().any(|process| process.pid == other));
    let scan = running
        .unlooked(&processes)
        .read(processes, butterpollo_win_io::process::image_path);
    assert!(!running.exited(Some(&scan)).unwrap());
    let tracked = running.steam_tracked();
    assert!(!tracked.is_empty() && !tracked.contains(&other));
    let program = butterpollo_win_io::process::image_path(tracked[0]).unwrap();
    assert!(program.ends_with("emulator.exe"), "{program}");

    let emulator = tracked[0];
    running.stop();
    let until = std::time::Instant::now() + Duration::from_secs(5);
    while butterpollo_win_io::process::creation_time(emulator) != 0 {
        assert!(std::time::Instant::now() < until, "the emulator still runs");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!folder.ends_within(other, Duration::from_millis(300)));
}
