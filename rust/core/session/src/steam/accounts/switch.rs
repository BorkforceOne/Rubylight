//! Changing the account Steam is signed in with before a game starts, and changing it back.
//!
//! The PC's side is behind [`Pc`], so every case runs against a made-up Steam. The rules:
//! * nothing changes while a game runs, something downloads or someone at the PC uses Steam;
//! * Steam is asked to close and never killed;
//! * a launch never waits on a doubt: Steam goes back to what it was and the game starts as it
//!   always did ([`for_launch`]). It is refused only while Steam can't be brought back from an
//!   account this host signed in for another device, whose games and saves are not this one's;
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
/// The whole change.
const WHOLE: Duration = Duration::from_secs(60);
/// A change and what puts it back. With a return that a launch may have to wait for first
/// ([`CLOSES`]) it is still shorter than the 120 s a device waits.
const LAUNCH: Duration = Duration::from_secs(85);
/// How long nobody may have played before the account from before comes back.
pub const RETURN_AFTER: Duration = Duration::from_secs(120);
/// Someone who touched the PC this recently, with a Steam window open, uses Steam.
pub const PRESENT: Duration = Duration::from_secs(5 * 60);
/// How many looks, a minute apart, a Steam that was asked to close may still take to do it. After
/// that it stays open for good, and one that closes was closed by somebody.
const CLOSING_LOOKS: u8 = 5;
/// How often the account from before is put back without a launch asking for it. A Steam that
/// signs in to the other one again and again is not restarted for ever.
const RETURNS: u8 = 3;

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
    /// Whether a game runs; none when Steam does not say.
    pub game: Option<bool>,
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
    /// The Windows user whose Steam this is, none when nobody is signed in to Windows.
    fn user(&mut self) -> Option<String>;
    fn look(&mut self) -> Look;
    /// The text of Steam's account list, none when it can't be read.
    fn list(&mut self) -> Option<String>;
    fn choice(&mut self) -> Choice;
    /// Set the automatic sign-in and the account list's text. Only with Steam closed.
    fn set(&mut self, choice: &Choice, list: &str) -> bool;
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
    /// The Windows user whose Steam was changed: every Windows user has their own choice.
    pub user: String,
    /// The account before the first change; none when Steam signed nobody in by itself.
    pub before: Option<u64>,
    /// The account changed to.
    pub to: u64,
    /// Whether Steam ran before the first change.
    pub ran: bool,
    /// The last change did not finish: this is put back even when the owner wants no return.
    #[serde(default)]
    pub failed: bool,
    /// Looks left for a Steam that was asked to close and has not yet; 0 for none.
    #[serde(default)]
    pub closing: u8,
    /// How often the account from before was put back. The note goes once Steam was seen in it.
    #[serde(default)]
    pub returned: u8,
}

impl Note {
    /// Whether this is put back without a launch asking for it. `returns`: the owner wants the
    /// account from before back after the stream. Without that, the note still says whose account
    /// Steam is in.
    pub fn due(&self, returns: bool) -> bool {
        (self.failed || returns) && self.returned < RETURNS
    }
}

/// Why the account was not changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    NotInstalled,
    ListUnreadable,
    Unknown,
    NeedsPassword,
    /// The account signed in now could not come back by itself.
    NotRemembered,
    /// The account from before is no longer in Steam's list.
    BeforeGone,
    /// A change under another Windows user still waits.
    OtherUser,
    GameRuns,
    GameUnknown,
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
    pub const ALL: [Self; 17] = [
        Self::NotInstalled,
        Self::ListUnreadable,
        Self::Unknown,
        Self::NeedsPassword,
        Self::NotRemembered,
        Self::BeforeGone,
        Self::OtherUser,
        Self::GameRuns,
        Self::GameUnknown,
        Self::Downloading,
        Self::InUse,
        Self::Busy,
        Self::StaysOpen,
        Self::WaitsForSignIn,
        Self::OtherAccount,
        Self::NotWritten,
        Self::Stopped,
    ];
    fn why(self) -> &'static str {
        match self {
            Self::NotInstalled => "Steam was not found on the PC.",
            Self::ListUnreadable => {
                "The PC can't read Steam's list of accounts. Start Steam on the PC once."
            }
            Self::Unknown => {
                "Steam on the PC no longer knows the chosen account. Sign in to it once in Steam on the PC, with Remember me on."
            }
            Self::NeedsPassword => {
                "Steam asks for the password of the chosen account. Sign in to it once in Steam on the PC, with Remember me on."
            }
            Self::NotRemembered => {
                "Steam would ask for the password of the account that is signed in now, so it stays. Sign in to that account once more in Steam on the PC, with Remember me on."
            }
            Self::BeforeGone => "The account from before is no longer in Steam's list on the PC.",
            Self::OtherUser => {
                "The account was last changed for another Windows user of the PC, who has to sign in to Windows first."
            }
            Self::GameRuns => "Another game is running in Steam on the PC.",
            Self::GameUnknown => "Steam on the PC does not say whether a game is running.",
            Self::Downloading => "Steam on the PC is downloading.",
            Self::InUse => "Someone is using Steam on the PC right now.",
            Self::Busy => "Steam on the PC is starting or updating itself.",
            Self::StaysOpen => "Steam on the PC did not close.",
            Self::WaitsForSignIn => {
                "Steam on the PC did not sign in to the chosen account. Sign in to it once on the PC. If Steam asks which account to use each time it starts, turn that off in Steam under Settings, Interface."
            }
            Self::OtherAccount => {
                "Steam on the PC signed in to another account than the chosen one."
            }
            Self::NotWritten => {
                "The PC could not change Steam's account. The host log on the PC says why."
            }
            Self::Stopped => "The launch was stopped.",
        }
    }
    /// For the device whose game starts all the same. Names nobody, as every text here.
    pub fn kept(self) -> String {
        format!(
            "The game uses the Steam account that is signed in on the PC, not the one chosen for this device. {}",
            self.why()
        )
    }
}

/// Why a launch was refused: Steam could not be brought back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Blocked {
    pub why: Refusal,
    /// Steam is in the account of another device, and not halfway to this one's.
    pub other_device: bool,
}

impl Blocked {
    /// For the device: whose turn it is and what to do. It may not see the other account, so
    /// neither that one nor its device is named.
    pub fn text(self) -> String {
        let whose = if self.other_device {
            "Steam on the PC still uses the account of the device that played before, and that one goes first."
        } else {
            "Steam on the PC stopped halfway through the change to this device's account."
        };
        let then = match self.why {
            Refusal::GameRuns => "Its game is still running. Close that game, then try again.",
            Refusal::Downloading => {
                "Steam is downloading. Wait until it is done or pause it on the PC, then try again."
            }
            Refusal::InUse => {
                "Someone is using Steam on the PC right now. Try again when they are done."
            }
            Refusal::Busy => "Steam is starting or updating itself. Try again in a few minutes.",
            Refusal::StaysOpen => {
                "Steam did not close when asked. Close it on the PC, then try again."
            }
            Refusal::GameUnknown => {
                "Steam does not say whether a game is running. Close Steam on the PC, then try again."
            }
            Refusal::BeforeGone => {
                "The account from before is no longer in Steam's list. Open Steam on the PC and sign in to the account to use there, or choose one for this device in Rubylight on the PC, then try again."
            }
            Refusal::Stopped => "Try again in a moment.",
            Refusal::NotInstalled
            | Refusal::ListUnreadable
            | Refusal::Unknown
            | Refusal::NeedsPassword
            | Refusal::NotRemembered
            | Refusal::OtherUser
            | Refusal::WaitsForSignIn
            | Refusal::OtherAccount
            | Refusal::NotWritten => {
                "Open Steam on the PC and sign in to the account that is usually used there, then try again."
            }
        };
        format!("The game was not started. {whose} {then}")
    }
}

/// How a launch goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Launch {
    /// With the account it should have.
    Ready(Ready),
    /// Without the change, in the account the PC had before any change of this host's.
    Kept(Refusal),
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
    /// And Steam starts again. Its note stays until it was seen in the account from before.
    Started,
    /// Somebody has chosen the account by now: nothing to put back.
    Dropped,
    /// Steam is in the account from before, but its note stays: it may still close, or start in
    /// the other one next time.
    Later,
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
    } else if look.game == Some(true) {
        Some(Refusal::GameRuns)
    } else if look.game.is_none() && matches!(look.client, Client::SignedIn(_)) {
        // Not knowing is no reason to close anything.
        Some(Refusal::GameUnknown)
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
    let end = pc.clock().saturating_add(limit);
    until_at(pc, end, done)
}

fn until_at(pc: &mut impl Pc, end: Duration, done: impl Fn(&Look) -> bool) -> Result<Look, Look> {
    loop {
        let look = pc.look();
        if done(&look) {
            return Ok(look);
        }
        if pc.clock() >= end || !pc.wait() {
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

/// What a launch does about its account: `wanted`, or none for a device without one. `stands` is
/// the note of a change that was not put back, whether the owner wants that after a stream or not:
/// a game never starts in the account of another device. An error refuses the launch, and leaves
/// the note for a later try.
pub fn for_launch(
    pc: &mut impl Pc,
    wanted: Option<u64>,
    stands: Option<Note>,
) -> Result<Launch, Blocked> {
    let end = pc.clock().saturating_add(LAUNCH);
    let user = pc.user();
    if stands
        .as_ref()
        .is_some_and(|note| Some(&note.user) != user.as_ref())
    {
        // This user's Steam was never changed. The note waits for its own user.
        return Ok(match wanted {
            Some(wanted) if pc.look().client != Client::SignedIn(number(wanted)) => {
                Launch::Kept(Refusal::OtherUser)
            }
            _ => Launch::Ready(Ready::Already),
        });
    }
    let mut stands = stands;
    let why = match (wanted, user) {
        (Some(_), None) => Some(Refusal::ListUnreadable),
        (Some(wanted), Some(user)) => match play_as(pc, wanted, &user, &mut stands) {
            Ok(ready) => return Ok(Launch::Ready(ready)),
            Err(why) => Some(why),
        },
        (None, _) => None,
    };
    let Some(note) = stands else {
        // Steam was not touched, and nobody's change stands.
        return Ok(why.map_or(Launch::Ready(Ready::Already), Launch::Kept));
    };
    let blocked = |why| Blocked {
        why,
        other_device: wanted != Some(note.to),
    };
    let returned = back_by(pc, &note, end, CLOSES).map_err(blocked)?;
    if returned == Returned::Started {
        confirm(pc, &note, end).map_err(blocked)?;
    }
    Ok(match (why, returned) {
        (Some(why), _) => Launch::Kept(why),
        (None, Returned::Done | Returned::Started) => Launch::Ready(Ready::Changed),
        (None, Returned::Dropped | Returned::Later) => Launch::Ready(Ready::Already),
    })
}

/// Did Steam take the account back? The game's own start then also reaches a Steam that is up.
/// One that is slow keeps the note, for a later look.
fn confirm(pc: &mut impl Pc, note: &Note, end: Duration) -> Result<(), Refusal> {
    let end = end.min(pc.clock().saturating_add(SETTLE));
    let up = |look: &Look| match look.client {
        Client::SignedIn(_) => true,
        Client::SignedOut => note.before.is_none(),
        Client::Starting | Client::Closed => false,
    };
    match until_at(pc, end, up) {
        Ok(look)
            if look.client == Client::SignedIn(number(note.to)) && note.before != Some(note.to) =>
        {
            Err(Refusal::OtherAccount)
        }
        Ok(_) => {
            pc.note(None);
            Ok(())
        }
        Err(_) => Ok(()),
    }
}

/// Makes `wanted` the account Steam is signed in with. `stands` is the note of a change that was
/// not put back yet, whose account from before stays the one to return to. It becomes the note of
/// this change once that begins, for the caller to put back after an error.
fn play_as(
    pc: &mut impl Pc,
    wanted: u64,
    user: &str,
    stands: &mut Option<Note>,
) -> Result<Ready, Refusal> {
    let began = pc.clock();
    let list = read(pc)?;
    let account = find(&list, wanted).ok_or(Refusal::Unknown)?.clone();
    let there = Client::SignedIn(number(wanted));
    let mut look =
        until(pc, SETTLE, |look| look.client != Client::Starting).map_err(|_| Refusal::Busy)?;
    if look.client == there {
        // An earlier change that seemed to fail came through after all.
        if let Some(note) = stands.take_if(|note| note.to == wanted) {
            came_through(pc, note);
        }
        return Ok(Ready::Already);
    }
    if look.client != Client::Closed && stands.as_ref().is_some_and(|note| note.closing > 0) {
        // A Steam that is just closing is put right first.
        return Err(Refusal::StaysOpen);
    }
    if !account.remembered {
        return Err(Refusal::NeedsPassword);
    }
    let before = stays_possible(pc, &list, &look)?;
    if look.game == Some(true) {
        look = until(pc, GAME_ENDS, |look| look.game != Some(true)).unwrap_or_else(|look| look);
    }
    if let Some(why) = busy(&look) {
        return Err(why);
    }
    // Is somebody else signed in by now, the earlier change is over.
    let earlier = stands.clone().filter(|note| match look.client {
        Client::SignedIn(n) => n == number(note.to),
        _ => true,
    });
    let first = Note {
        user: user.to_owned(),
        before,
        to: wanted,
        ran: look.client != Client::Closed,
        failed: true,
        closing: 0,
        returned: 0,
    };
    let note = match &earlier {
        Some(earlier) => Note {
            before: earlier.before,
            ran: earlier.ran,
            ..first
        },
        None => first,
    };
    // Written before anything changes. It says "failed" until the wanted account is signed in.
    if !pc.note(Some(&note)) {
        // Nothing changed: the earlier note, if any, still tells the truth.
        pc.note(earlier.as_ref());
        *stands = earlier;
        return Err(Refusal::NotWritten);
    }
    if look.client != Client::Closed {
        let asked = pc.close();
        if !asked || until(pc, CLOSES, |look| look.client == Client::Closed).is_err() {
            // The choice is untouched. A Steam that was asked may close later: then it is started
            // again, from this note.
            let open = Note {
                failed: true,
                closing: if asked { CLOSING_LOOKS } else { 0 },
                ..earlier.clone().unwrap_or(note)
            };
            *stands = if asked { Some(open) } else { earlier };
            pc.note(stands.as_ref());
            return Err(if asked {
                Refusal::StaysOpen
            } else {
                Refusal::NotWritten
            });
        }
    }
    *stands = Some(note.clone());
    set(pc, Some(&account))?;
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
            // The device before this one, whose account the caller has to put back.
            Client::SignedIn(n) => {
                if let Some(earlier) = earlier.filter(|earlier| n == number(earlier.to)) {
                    let still = Note {
                        failed: true,
                        ..earlier
                    };
                    pc.note(Some(&still));
                    *stands = Some(still);
                }
                return Err(Refusal::OtherAccount);
            }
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

/// The account Steam is in now, or would sign in to by itself, when it can come back to it without
/// anybody typing a password; none when it signs nobody in.
fn stays_possible(pc: &mut impl Pc, list: &[Account], look: &Look) -> Result<Option<u64>, Refusal> {
    if let Client::SignedIn(n) = look.client {
        return list
            .iter()
            .find(|account| number(account.id) == n && account.remembered)
            .map(|account| Some(account.id))
            .ok_or(Refusal::NotRemembered);
    }
    // Nobody is signed out here: where Steam would ask, it asks again afterwards.
    let login = pc.choice().login;
    Ok(list
        .iter()
        .find(|account| account.login.eq_ignore_ascii_case(&login))
        .map(|account| account.id))
}

/// The account of `note` is signed in. Is it the one from before, nothing is left to return to.
fn came_through(pc: &mut impl Pc, note: Note) {
    if note.before == Some(note.to) {
        pc.note(None);
    } else {
        pc.note(Some(&Note {
            failed: false,
            closing: 0,
            returned: 0,
            ..note
        }));
    }
}

/// Chooses `account`, or none, for Steam's next start, from the list as Steam left it when it
/// closed.
fn set(pc: &mut impl Pc, account: Option<&Account>) -> Result<(), Refusal> {
    let text = pc.list().ok_or(Refusal::ListUnreadable)?;
    let list = choose(&text, account.map(|account| account.id))
        .map_err(|Damaged| Refusal::ListUnreadable)?;
    let choice = Choice {
        login: account.map_or_else(String::new, |account| account.login.clone()),
    };
    // Chosen already, as after a change that could not be written: nothing to write.
    if (list == text && pc.choice() == choice) || pc.set(&choice, &list) {
        Ok(())
    } else {
        Err(Refusal::NotWritten)
    }
}

/// Puts the account from before `note` back, without a launch waiting for it. An error leaves the
/// note, for a later try.
pub fn put_back(pc: &mut impl Pc, note: &Note) -> Result<Returned, Refusal> {
    if pc.user().as_ref() != Some(&note.user) {
        return Err(Refusal::OtherUser);
    }
    back_by(pc, note, Duration::MAX, Duration::ZERO)
}

/// Whether Steam's next start would still sign in to the account of `note`.
fn still_chosen(pc: &mut impl Pc, note: &Note) -> bool {
    let login = pc.choice().login;
    read(pc).is_ok_and(|list| {
        find(&list, note.to)
            .is_some_and(|account| account.chosen || account.login.eq_ignore_ascii_case(&login))
    })
}

/// [`put_back`] until `end` at most. `patience` is how long a Steam that starts, or that was asked
/// to close before, is waited for.
fn back_by(
    pc: &mut impl Pc,
    note: &Note,
    end: Duration,
    patience: Duration,
) -> Result<Returned, Refusal> {
    let settled = end.min(pc.clock().saturating_add(patience.min(SETTLE)));
    let mut look =
        until_at(pc, settled, |look| look.client != Client::Starting).map_err(|_| Refusal::Busy)?;
    let other = |look: &Look| matches!(look.client, Client::SignedIn(n) if n != number(note.to));
    if note.closing > 0 && other(&look) {
        let closed = end.min(pc.clock().saturating_add(patience));
        look =
            until_at(pc, closed, |look| look.client == Client::Closed).unwrap_or_else(|look| look);
        if look.client != Client::Closed {
            let left = note.closing - 1;
            let waits = Note {
                closing: left,
                ..note.clone()
            };
            pc.note((left > 0).then_some(&waits));
            return Ok(if left > 0 {
                Returned::Later
            } else {
                Returned::Dropped
            });
        }
    }
    if other(&look) {
        // As before already, or somebody else. After a failed change the choice for the next start
        // may still be the device's: it is corrected once Steam is closed, which is not for this
        // host to do, and neither is starting it again then.
        if note.failed && still_chosen(pc, note) {
            // Looked at every minute: written once.
            if note.ran {
                pc.note(Some(&Note {
                    ran: false,
                    ..note.clone()
                }));
            }
            return Ok(Returned::Later);
        }
        pc.note(None);
        return Ok(Returned::Dropped);
    }
    let theirs = match look.client {
        Client::Starting => return Err(Refusal::Busy),
        Client::SignedIn(_) => true,
        // Asking is how Steam was left when nobody could be signed in. After a change that came
        // through, someone signed out: that is their choice.
        Client::SignedOut => note.failed && note.returned == 0,
        // Set while it was closed, unless somebody has chosen another account since.
        Client::Closed => (note.failed && note.returned == 0) || still_chosen(pc, note),
    };
    if !theirs {
        pc.note(None);
        return Ok(Returned::Dropped);
    }
    let list = read(pc)?;
    let before = match note.before {
        Some(id) => Some(find(&list, id).ok_or(Refusal::BeforeGone)?.clone()),
        None => None,
    };
    if let Some(why) = busy(&look) {
        return Err(why);
    }
    let was_open = look.client != Client::Closed;
    // Unfinished from here on, so a host that stops now starts Steam again when it is back.
    let unfinished = Note {
        failed: note.failed || was_open,
        closing: 0,
        ..note.clone()
    };
    if !pc.note(Some(&unfinished)) {
        return Err(Refusal::NotWritten);
    }
    if was_open {
        let asked = pc.close();
        let closed = end.min(pc.clock().saturating_add(CLOSES));
        if !asked || until_at(pc, closed, |look| look.client == Client::Closed).is_err() {
            return Err(Refusal::StaysOpen);
        }
    }
    // Where Steam signed nobody in by itself, it asks again.
    set(pc, before.as_ref())?;
    // Steam runs again where it ran before, unless the player closed it in the meantime.
    if !note.ran || !(was_open || note.failed) {
        pc.note(None);
        return Ok(Returned::Done);
    }
    // The note stays until Steam was seen in the account from before.
    pc.note(Some(&Note {
        failed: true,
        returned: note.returned.saturating_add(1),
        ..unfinished
    }));
    if !pc.start() {
        return Err(Refusal::NotWritten);
    }
    Ok(Returned::Started)
}

#[cfg(test)]
mod tests;
