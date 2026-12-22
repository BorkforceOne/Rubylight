//! Changing the account Steam is signed in with before a game starts, and changing it back.
//!
//! The PC's side is behind [`Pc`], so every case runs against a made-up Steam. The rules:
//! * nothing changes while a game runs, something downloads or someone at the PC uses Steam;
//! * Steam is asked to close and never killed;
//! * the game may start only once Steam says the wanted account is signed in;
//! * what was there before is written down first ([`Note`]), so a failed change, a crash of the
//!   host or a restart of the PC can still be put right.
use super::{Account, Damaged, accounts, choose, number};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The note's file in the host's profile.
pub const NOTE_FILE: &str = "steam-account.json";
/// How often Steam is looked at while something is waited for.
pub const STEP: Duration = Duration::from_millis(500);
/// How long Steam may still be starting when a launch finds it so.
const SETTLE: Duration = Duration::from_secs(20);
/// How long a game that was just closed may still count as running.
const GAME_ENDS: Duration = Duration::from_secs(10);
/// How long Steam may take to close. It waits for the saves of the last game to upload.
const CLOSES: Duration = Duration::from_secs(30);
/// How long Steam's window may be up with nobody signed in. Steam signs a remembered account in
/// within seconds; longer means it waits for a password, a code or a choice.
const SIGNS_IN: Duration = Duration::from_secs(40);
/// The whole change, shorter than one preparation command may take.
const WHOLE: Duration = Duration::from_secs(90);
/// How long nobody may have played before the account from before comes back.
pub const RETURN_AFTER: Duration = Duration::from_secs(120);
/// Someone who touched the PC this recently, with a Steam window open, uses Steam.
pub const PRESENT: Duration = Duration::from_secs(5 * 60);

/// Steam as it is right now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Client {
    Closed,
    /// Running without its windows yet: starting, or updating itself.
    Starting,
    /// Up, with nobody signed in.
    SignedOut,
    /// Up, with the account of this number ([`number`]).
    SignedIn(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub client: Client,
    pub game: bool,
    pub download: bool,
    /// Someone at the PC uses Steam ([`person_uses_steam`]).
    pub person: bool,
}

/// What Steam's automatic sign-in is set to.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Choice {
    /// The login name; empty when none is set.
    pub login: String,
}

/// The PC as this module needs it.
pub trait Pc {
    fn look(&mut self) -> Look;
    /// The text of Steam's account list, none when it can't be read.
    fn list(&mut self) -> Option<String>;
    fn choice(&mut self) -> Choice;
    /// Set the automatic sign-in and, when given, the account list's text. Only with Steam closed.
    fn set(&mut self, choice: &Choice, list: Option<&str>) -> bool;
    /// Ask Steam to close, as its own menu does. Returns at once.
    fn close(&mut self) -> bool;
    /// Start Steam without a window. Returns at once.
    fn start(&mut self) -> bool;
    /// Write the note down, or remove it.
    fn note(&mut self, note: Option<&Note>) -> bool;
    /// Wait for [`STEP`]. False when the launch was stopped meanwhile.
    fn wait(&mut self) -> bool;
    /// Time since any fixed moment.
    fn clock(&self) -> Duration;
}

/// What a change has to put back. Account ids only, no names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    /// The account before the first change; none when Steam signed nobody in by itself.
    pub before: Option<u64>,
    /// The account changed to.
    pub to: u64,
    /// Whether Steam ran before the first change.
    pub ran: bool,
    /// The last change did not finish: this is put back even when the owner wants no return.
    #[serde(default)]
    pub failed: bool,
}

/// Why the account was not changed. The text goes to the device, so it names nobody.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotInstalled,
    ListUnreadable,
    Unknown,
    NeedsPassword,
    GameRuns,
    Downloading,
    InUse,
    Busy,
    StaysOpen,
    WaitsForSignIn,
    OtherAccount,
    NotWritten,
    Stopped,
}

impl Refusal {
    pub const ALL: [Self; 13] = [
        Self::NotInstalled,
        Self::ListUnreadable,
        Self::Unknown,
        Self::NeedsPassword,
        Self::GameRuns,
        Self::Downloading,
        Self::InUse,
        Self::Busy,
        Self::StaysOpen,
        Self::WaitsForSignIn,
        Self::OtherAccount,
        Self::NotWritten,
        Self::Stopped,
    ];
    pub fn text(self) -> &'static str {
        match self {
            Self::NotInstalled => {
                "A Steam account is chosen for this device, but Steam was not found on the PC."
            }
            Self::ListUnreadable => {
                "The PC can't read Steam's list of accounts, so it did not change the account. Start Steam on the PC once, then try again."
            }
            Self::Unknown => {
                "Steam on the PC no longer knows the account chosen for this device. Sign in to it once in Steam on the PC, with Remember me on."
            }
            Self::NeedsPassword => {
                "Steam asks for the password of the account chosen for this device. Sign in to it once in Steam on the PC, with Remember me on."
            }
            Self::GameRuns => {
                "A game is running in Steam on the PC with another account. Close it first, then try again."
            }
            Self::Downloading => {
                "Steam on the PC is downloading with another account. Try again when it is done, or pause the download on the PC."
            }
            Self::InUse => {
                "Someone is using Steam on the PC right now. Try again when they are done."
            }
            Self::Busy => {
                "Steam on the PC is starting or updating itself. Try again in a few minutes."
            }
            Self::StaysOpen => {
                "Steam on the PC did not close, so the account stays as it is. Try again in a moment."
            }
            Self::WaitsForSignIn => {
                "Steam on the PC did not sign in to the account chosen for this device. Sign in to it once on the PC. If Steam asks which account to use each time it starts, turn that off in Steam under Settings, Interface."
            }
            Self::OtherAccount => {
                "Steam on the PC signed in to another account than the one chosen for this device, so the game was not started."
            }
            Self::NotWritten => {
                "The PC could not change the Steam account. The host log on the PC says why."
            }
            Self::Stopped => "The launch was stopped before the game started.",
        }
    }
}

/// What a launch found or did. The game may start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ready {
    /// The wanted account was signed in already.
    Already,
    Changed,
}

/// What came of putting the account back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Returned {
    Done,
    /// The account is another one by now, or the one from before is gone: nothing to put back.
    Dropped,
}

/// Whether someone at the PC uses Steam: one of its windows is open and the PC was touched within
/// [`PRESENT`]. `stream_ended` is how long ago the last stream ended, whose input reaches Windows
/// as if it came from the desk: only input after it counts.
pub fn person_uses_steam(
    window_open: bool,
    last_input: Option<Duration>,
    stream_ended: Option<Duration>,
) -> bool {
    // Windows not saying when the PC was last touched counts as someone being there.
    let last_input = last_input.unwrap_or_default();
    window_open && last_input < PRESENT && stream_ended.is_none_or(|ended| last_input < ended)
}

/// Whether what Steam does right now forbids closing it.
fn busy(look: &Look) -> Option<Refusal> {
    if look.client == Client::Closed {
        None
    } else if look.game {
        Some(Refusal::GameRuns)
    } else if look.download {
        Some(Refusal::Downloading)
    } else if look.person {
        Some(Refusal::InUse)
    } else {
        None
    }
}

/// Looks until `done` says so, at most `limit` long.
fn until(pc: &mut impl Pc, limit: Duration, done: impl Fn(&Look) -> bool) -> Result<Look, Look> {
    let from = pc.clock();
    loop {
        let look = pc.look();
        if done(&look) {
            return Ok(look);
        }
        if pc.clock().saturating_sub(from) >= limit || !pc.wait() {
            return Err(look);
        }
    }
}

fn find(list: &[Account], id: u64) -> Option<&Account> {
    list.iter().find(|account| account.id == id)
}

fn read(pc: &mut impl Pc) -> Result<Vec<Account>, Refusal> {
    let text = pc.list().ok_or(Refusal::ListUnreadable)?;
    accounts(&text).map_err(|Damaged| Refusal::ListUnreadable)
}

/// Makes `wanted` the account Steam is signed in with. `earlier` is the note of a change that was
/// not put back yet; its account from before stays the one to return to.
pub fn play_as(pc: &mut impl Pc, wanted: u64, earlier: Option<Note>) -> Result<Ready, Refusal> {
    let began = pc.clock();
    let list = read(pc)?;
    let account = find(&list, wanted).ok_or(Refusal::Unknown)?.clone();
    let there = Client::SignedIn(number(wanted));
    let mut look =
        until(pc, SETTLE, |look| look.client != Client::Starting).map_err(|_| Refusal::Busy)?;
    if look.client == there {
        // An earlier change that seemed to fail came through after all.
        if let Some(note) = earlier.filter(|note| note.to == wanted) {
            came_through(pc, note);
        }
        return Ok(Ready::Already);
    }
    if !account.remembered {
        return Err(Refusal::NeedsPassword);
    }
    if look.game {
        look = until(pc, GAME_ENDS, |look| !look.game).unwrap_or_else(|look| look);
    }
    if let Some(why) = busy(&look) {
        return Err(why);
    }
    let note = Note {
        to: wanted,
        failed: true,
        ..earlier.unwrap_or_else(|| Note {
            before: match look.client {
                Client::SignedIn(n) => list.iter().find(|a| number(a.id) == n).map(|a| a.id),
                _ => {
                    let login = pc.choice().login;
                    list.iter()
                        .find(|a| a.login.eq_ignore_ascii_case(&login))
                        .map(|a| a.id)
                }
            },
            to: wanted,
            ran: look.client != Client::Closed,
            failed: true,
        })
    };
    // Written before anything changes. It says "failed" until the wanted account is signed in.
    if !pc.note(Some(&note)) {
        return Err(Refusal::NotWritten);
    }
    if look.client != Client::Closed {
        let asked = pc.close();
        if !asked || until(pc, CLOSES, |look| look.client == Client::Closed).is_err() {
            // The choice is untouched. A Steam that still closes is started again from the note.
            return Err(if asked {
                Refusal::StaysOpen
            } else {
                Refusal::NotWritten
            });
        }
    }
    set(pc, &account)?;
    if !pc.start() {
        return Err(Refusal::NotWritten);
    }
    let mut signed_out_since = None;
    loop {
        let look = pc.look();
        let now = pc.clock();
        match look.client {
            client if client == there => {
                came_through(pc, note);
                return Ok(Ready::Changed);
            }
            Client::SignedIn(_) => return Err(Refusal::OtherAccount),
            Client::SignedOut => {
                let since = *signed_out_since.get_or_insert(now);
                if now.saturating_sub(since) >= SIGNS_IN {
                    return Err(Refusal::WaitsForSignIn);
                }
            }
            Client::Starting | Client::Closed => signed_out_since = None,
        }
        if now.saturating_sub(began) >= WHOLE {
            return Err(Refusal::Busy);
        }
        if !pc.wait() {
            return Err(Refusal::Stopped);
        }
    }
}

/// The account of `note` is signed in. Is it the one from before, nothing is left to return to.
fn came_through(pc: &mut impl Pc, note: Note) {
    if note.before == Some(note.to) {
        pc.note(None);
    } else {
        pc.note(Some(&Note {
            failed: false,
            ..note
        }));
    }
}

/// Chooses `account` for Steam's next start, from the list as Steam left it when it closed.
fn set(pc: &mut impl Pc, account: &Account) -> Result<(), Refusal> {
    let list = pc
        .list()
        .and_then(|text| choose(&text, account.id).ok())
        .ok_or(Refusal::ListUnreadable)?;
    let choice = Choice {
        login: account.login.clone(),
    };
    if pc.set(&choice, Some(&list)) {
        Ok(())
    } else {
        Err(Refusal::NotWritten)
    }
}

/// Puts the account from before `note` back. An error leaves the note, for a later try.
pub fn put_back(pc: &mut impl Pc, note: &Note) -> Result<Returned, Refusal> {
    let look = pc.look();
    let list = read(pc)?;
    let theirs = match look.client {
        Client::Starting => return Err(Refusal::Busy),
        Client::SignedIn(n) => n == number(note.to),
        // After a change that came through, someone signed out: that is their choice.
        Client::SignedOut => note.failed,
        // Set while it was closed, unless somebody has chosen another account since.
        Client::Closed => {
            note.failed
                || find(&list, note.to)
                    .is_some_and(|a| a.login.eq_ignore_ascii_case(&pc.choice().login))
        }
    };
    if !theirs {
        // Signed in as before already, or as somebody else.
        pc.note(None);
        return Ok(Returned::Dropped);
    }
    let before = match note.before {
        Some(id) => match find(&list, id) {
            Some(account) => Some(account.clone()),
            None => {
                pc.note(None);
                return Ok(Returned::Dropped);
            }
        },
        None => None,
    };
    if let Some(why) = busy(&look) {
        return Err(why);
    }
    let was_open = look.client != Client::Closed;
    // Unfinished from here on, so a host that stops now starts Steam again when it is back.
    let unfinished = Note {
        failed: note.failed || was_open,
        ..note.clone()
    };
    if !pc.note(Some(&unfinished)) {
        return Err(Refusal::NotWritten);
    }
    if was_open && (!pc.close() || until(pc, CLOSES, |look| look.client == Client::Closed).is_err())
    {
        return Err(Refusal::StaysOpen);
    }
    match &before {
        Some(account) => set(pc, account)?,
        // Steam signed nobody in by itself: it asks again.
        None => {
            if !pc.set(&Choice::default(), None) {
                return Err(Refusal::NotWritten);
            }
        }
    }
    // Steam runs again where it ran before, unless the player closed it in the meantime.
    if note.ran && (was_open || note.failed) && !pc.start() {
        return Err(Refusal::NotWritten);
    }
    pc.note(None);
    Ok(Returned::Done)
}

#[cfg(test)]
mod tests;
