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
}
