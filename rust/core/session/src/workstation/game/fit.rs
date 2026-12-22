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

#[cfg(test)]
mod tests {
    use super::*;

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
}
