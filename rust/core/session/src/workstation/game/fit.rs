//! Whether a library entry can run as a background game in its own Windows
//! session. Read before anything opens. What can't be known from the entry
//! shows later, as a game without a window or one that exits at once.

use super::refusal::Refusal;
use crate::nucleus::generic::{launcher, on_this_pc, refused_path};

/// A library entry as the host reads it. No part comes from the device.
#[derive(Clone, Copy, Debug)]
pub struct Entry<'a> {
    /// The program its command starts. `None` for a link.
    pub exe: Option<&'a str>,
    /// What the command passes to it.
    pub arguments: &'a str,
    /// The Windows folder, whose programs are no games.
    pub windows: &'a str,
}

impl Entry<'_> {
    /// The game's own .exe on one of this PC's drives. The file itself is
    /// not opened here: the host must not follow a path as SYSTEM.
    pub fn game(&self) -> Result<String, Refusal> {
        let exe = self
            .exe
            .map(str::trim)
            .filter(|exe| exe.to_ascii_lowercase().ends_with(".exe"))
            .ok_or(Refusal::NoExecutable)?;
        if launcher(exe) {
            return Err(Refusal::Launcher);
        }
        if refused_path(exe, self.windows).is_some() {
            return Err(Refusal::NoExecutable);
        }
        // The worker starts a pinned file and nothing else. Dropping the
        // options quietly could start the wrong game or a server.
        if !self.arguments.trim().is_empty() {
            return Err(Refusal::Options);
        }
        on_this_pc(exe).ok_or(Refusal::NoExecutable)
    }
}

/// A background start never runs a launcher, shell command or launch options.
/// The host can check the library entry without opening the user's files. Only
/// a fresh start needs to look up an imported game's executable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Direct(String),
    Steam(u32),
    Playnite(String),
}

/// Recognize only the commands Rubylight imports. A Steam ID alone can
/// survive an edit to the command, and a shortcut ID need not be a game.
pub fn imported(app: &crate::state::App) -> Option<Target> {
    let cmd = app.cmd.trim();
    if cmd.is_empty() {
        let id = app.extra.get("playnite-id")?.as_str()?.trim();
        return (!id.is_empty()).then(|| Target::Playnite(id.to_owned()));
    }
    if !cmd.to_ascii_lowercase().contains("steam://") {
        return None;
    }
    let value = serde_json::to_value(app).ok()?;
    let id = crate::steam::game_of(&value)?;
    (id != 0
        && !crate::steam::is_shortcut_app(&value)
        && cmd.eq_ignore_ascii_case(&crate::steam::launch_command(id)))
    .then_some(Target::Steam(id))
}

/// Playnite may also report a store client or an emulator outside the
/// game's folder. Only a single installed game with its own image fits.
pub fn playnite_game(
    id: &str,
    games: &[crate::playnite::Game],
    windows: &str,
) -> Result<String, Refusal> {
    let mut matches = games.iter().filter(|game| game.id.eq_ignore_ascii_case(id));
    let game = matches.next().ok_or(Refusal::NoExecutable)?;
    if matches.next().is_some() || !game.installed || !game.file_play {
        return Err(Refusal::NoExecutable);
    }
    let exe = Entry {
        exe: Some(&game.exe),
        arguments: &game.args,
        windows,
    }
    .game()?;
    let folder = on_this_pc(&game.install_dir).ok_or(Refusal::NoExecutable)?;
    let folder = folder.trim_end_matches('\\');
    if !folder.contains('\\')
        || !exe
            .get(..folder.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(folder))
        || exe.as_bytes().get(folder.len()) != Some(&b'\\')
    {
        return Err(Refusal::NoExecutable);
    }
    Ok(exe)
}

/// Never drop arguments such as `-game portal` or run the launcher itself.
pub fn steam_game(launch: &crate::steam::Launch, windows: &str) -> Result<String, Refusal> {
    if launch.vac {
        return Err(Refusal::AntiCheat);
    }
    Entry {
        exe: launch.exe.to_str(),
        arguments: &launch.arguments,
        windows,
    }
    .game()
}

/// The memory of one graphics card, in bytes.
#[derive(Clone, Copy, Debug)]
pub struct CardMemory {
    pub total: u64,
    pub used: u64,
}

/// A chip that shares the PC's memory calls less than this its own, and takes more as it needs it.
const OWN: u64 = 2 << 30;
/// Hardly a game gets by with less. Windows would make room at the cost of whoever plays at the PC.
const ROOM: u64 = 1 << 30;

/// Whether one of the PC's graphics cards has room for another game. Nobody knows beforehand how
/// much this one takes, so only a card that is as good as full counts, and only if Windows says so.
pub fn room(cards: &[CardMemory]) -> Result<(), Refusal> {
    let mut own = cards.iter().filter(|card| card.total >= OWN).peekable();
    if own.peek().is_none() || own.any(|card| card.total.saturating_sub(card.used) >= ROOM) {
        return Ok(());
    }
    Err(Refusal::CardFull)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_card_that_is_as_good_as_full_has_no_room() {
        const GB: u64 = 1 << 30;
        let card = |total, used| CardMemory { total, used };
        let full = card(8 * GB, 7 * GB + 1);
        for (cards, expected) in [
            (&[][..], Ok(())),
            (&[card(8 * GB, 7 * GB)], Ok(())),
            (&[full], Err(Refusal::CardFull)),
            // More in use than there is: some of it already lies in the PC's memory.
            (&[card(8 * GB, 9 * GB)], Err(Refusal::CardFull)),
            // The game may take the other card.
            (&[full, card(24 * GB, 3 * GB)], Ok(())),
            // A chip without memory of its own says nothing, alone or beside a card.
            (&[card(GB / 2, GB / 2)], Ok(())),
            (&[card(GB / 2, 0), full], Err(Refusal::CardFull)),
        ] {
            assert_eq!(room(cards), expected, "{cards:?}");
        }
    }

    fn game(exe: Option<&str>, arguments: &str) -> Result<String, Refusal> {
        Entry {
            exe,
            arguments,
            windows: r"C:\Windows",
        }
        .game()
    }

    #[test]
    fn only_a_games_own_exe_on_this_pc_fits() {
        assert_eq!(
            game(Some(r"D:\Games\Tunic\Tunic.exe"), "  "),
            Ok(r"D:\Games\Tunic\Tunic.exe".into())
        );
        for (exe, refusal) in [
            (None, Refusal::NoExecutable),
            (Some(""), Refusal::NoExecutable),
            (Some("steam://rungameid/570"), Refusal::NoExecutable),
            (Some("Tunic.exe"), Refusal::NoExecutable),
            (Some(r"D:\Games\start.bat"), Refusal::NoExecutable),
            (Some(r"\\nas\games\Tunic.exe"), Refusal::NoExecutable),
            (Some(r"C:\Windows\System32\cmd.exe"), Refusal::NoExecutable),
            (Some(r"C:\Steam\steam.exe"), Refusal::Launcher),
            (
                Some(r"C:\Playnite\Playnite.FullscreenApp.exe"),
                Refusal::Launcher,
            ),
        ] {
            assert_eq!(game(exe, ""), Err(refusal), "{exe:?}");
        }
        assert_eq!(
            game(Some(r"D:\Games\Tunic\Tunic.exe"), "-dedicated"),
            Err(Refusal::Options)
        );
    }

    #[test]
    fn only_a_matching_imported_steam_command_names_a_game() {
        let mut app: crate::state::App = serde_json::from_value(serde_json::json!({
            "name": "Duck", "steam-id": "42", "cmd": crate::steam::launch_command(42)
        }))
        .unwrap();
        assert_eq!(imported(&app), Some(Target::Steam(42)));
        for command in [
            crate::steam::launch_command(43),
            format!("{} -server", crate::steam::launch_command(42)),
            format!(
                "cmd /c start \"\" steam://rungameid/{}",
                crate::steam::shortcut_rungameid(42)
            ),
            r"C:\Games\Duck.exe".into(),
            String::new(),
        ] {
            app.cmd = command;
            assert_eq!(imported(&app), None);
        }
        app.extra.insert("playnite-id".into(), "duck".into());
        assert_eq!(imported(&app), Some(Target::Playnite("duck".into())));
    }

    #[test]
    fn imported_steam_games_keep_the_direct_start_checks_and_vac() {
        let windows = r"C:\Windows";
        let mut launch = crate::steam::Launch {
            exe: r"D:\Games\Duck\Duck.exe".into(),
            install_dir: r"D:\Games\Duck".into(),
            arguments: String::new(),
            vac: false,
        };
        assert_eq!(
            steam_game(&launch, windows).unwrap(),
            r"D:\Games\Duck\Duck.exe"
        );
        launch.vac = true;
        assert_eq!(steam_game(&launch, windows), Err(Refusal::AntiCheat));
        launch.vac = false;
        launch.arguments = "-server".into();
        assert_eq!(steam_game(&launch, windows), Err(Refusal::Options));
        launch.arguments.clear();
        launch.exe = r"D:\Games\Duck\DuckLauncher.exe".into();
        assert_eq!(steam_game(&launch, windows), Err(Refusal::Launcher));
    }

    #[test]
    fn playnite_must_name_one_installed_game_inside_its_own_folder() {
        let mut game = crate::playnite::Game {
            id: "DUCK".into(),
            file_play: true,
            installed: true,
            install_dir: "d:/games/duck/".into(),
            exe: r"D:\Games\Duck\bin\Duck.exe".into(),
            ..Default::default()
        };
        let resolve = |games: &[_]| playnite_game("duck", games, r"C:\Windows");
        assert_eq!(resolve(std::slice::from_ref(&game)).unwrap(), game.exe);
        assert_eq!(resolve(&[]), Err(Refusal::NoExecutable));
        assert_eq!(
            resolve(&[game.clone(), game.clone()]),
            Err(Refusal::NoExecutable)
        );
        game.file_play = false;
        assert_eq!(
            resolve(std::slice::from_ref(&game)),
            Err(Refusal::NoExecutable)
        );
        game.file_play = true;
        game.installed = false;
        assert_eq!(
            resolve(std::slice::from_ref(&game)),
            Err(Refusal::NoExecutable)
        );
        game.installed = true;
        game.args = "-server".into();
        assert_eq!(resolve(std::slice::from_ref(&game)), Err(Refusal::Options));
        game.args.clear();
        for path in [
            r"D:\Games\Duckling\Duck.exe",
            r"D:\Games\Duck\..\Other.exe",
            r"\\server\Duck.exe",
        ] {
            game.exe = path.into();
            assert_eq!(
                resolve(std::slice::from_ref(&game)),
                Err(Refusal::NoExecutable)
            );
        }
    }
}
