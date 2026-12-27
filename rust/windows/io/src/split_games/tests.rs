//! A pair of disposable game processes. No change to display settings or focus.
use super::*;
use butterpollo_session::split_games::Layout;
use windows::{Win32::UI::WindowsAndMessaging::*, core::w};

#[test]
fn rejects_aliases_before_starting_either_game() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let first = root.join("First & last.exe");
    let second = root.join("Second.exe");
    std::fs::write(&first, b"not an executable")?;
    std::fs::hard_link(&first, &second)?;
    let name = |path: &Path| {
        path.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_owned()
    };
    let pair = Pair {
        first: name(&first),
        second: name(&second),
        layout: Layout::SideBySide,
    };
    let error = launch(&pair).err().context("accepted a hard link")?;
    assert_eq!(error.to_string(), "Choose two different game executables");
    Ok(())
}

#[test]
#[ignore = "started twice by two_game_windows"]
fn game_window() -> Result<()> {
    // SAFETY: STATIC is a built-in window class. This thread owns the
    // window and its queue until WM_CLOSE or the test deadline.
    unsafe {
        let window = CreateWindowExW(
            WS_EX_NOACTIVATE,
            w!("STATIC"),
            w!("Rubylight split-screen test"),
            WS_POPUP,
            20,
            20,
            90,
            90,
            None,
            None,
            None,
            None,
        )?;
        // The first call honors this test process's hidden startup hint.
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        let deadline = Instant::now() + Duration::from_secs(30);
        while IsWindow(Some(window)).as_bool() && Instant::now() < deadline {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    Ok(())
}

#[test]
#[ignore = "shows two temporary windows on the interactive Windows desktop"]
fn two_game_windows() -> Result<()> {
    let start = || {
        Process::spawn(
            &std::env::current_exe()?,
            &[
                "--ignored".into(),
                "--exact".into(),
                "split_games::tests::game_window".into(),
            ],
            None,
            Target::User { elevated: false },
            &Default::default(),
            true,
        )
    };
    let games = [start()?, start()?];
    let ids = games.each_ref().map(|game| game.pid);
    let mut tiles = [Tile::default(), Tile::default()];
    let area = Rect {
        x: 40,
        y: 40,
        width: 400,
        height: 300,
    };
    for layout in [Layout::SideBySide, Layout::TopBottom] {
        let halves = layout.halves(area).unwrap();
        let started = Instant::now();
        loop {
            assert!(playing(
                &games,
                &mut tiles,
                Some(halves),
                started.elapsed(),
                |_, text| panic!("{text}")
            )?);
            let windows = windows_of(&ids.into());
            if ids.iter().enumerate().all(|(index, pid)| {
                windows
                    .iter()
                    .any(|w| w.pid == *pid && w.rect == halves[index])
            }) {
                break;
            }
            ensure!(
                started.elapsed() < Duration::from_secs(10),
                "windows did not reach {halves:?}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    games[0].stop_graceful(Duration::from_secs(2))?;
    let halves = Layout::TopBottom.halves(area);
    assert!(playing(
        &games,
        &mut tiles,
        halves,
        Duration::ZERO,
        |_, text| panic!("{text}")
    )?);
    assert_eq!(games[1].exit_code()?, None);
    let windows = windows_of(&ids.into());
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].pid, games[1].pid);
    assert_eq!(windows[0].rect, halves.unwrap()[1]);
    games[1].stop_graceful(Duration::from_secs(2))?;
    assert!(!playing(
        &games,
        &mut tiles,
        halves,
        Duration::ZERO,
        |_, text| panic!("{text}")
    )?);
    Ok(())
}
