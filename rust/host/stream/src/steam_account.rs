//! The Steam account a device plays with (`steam_account`): changed before its Steam game starts
//! and, when the owner wants it, changed back once nobody has played for a while. The rules are in
//! `butterpollo_session::steam::accounts::switch`; this is the PC they run on.
//!
//! No name, login or id of an account is logged or sent to a device. Names go to the console only
//! ([`list`]).
use crate::state::Shared;
use anyhow::{Result, bail};
use butterpollo_config::config::Config;
use butterpollo_session::{
    launcher_prompt::launcher_of,
    state::App,
    steam::{
        self,
        accounts::{
            self, number,
            switch::{
                self, Choice, Client, Launch, Look, NOTE_FILE, Note, Pc, RETURN_AFTER, Ready,
                Refusal, STEP,
            },
        },
    },
};
use butterpollo_win_io::{
    process::{CommandCancellation, Process, Target},
    steam::account,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// The launch argument the host sets to the account of this launch's effective settings, empty for
/// none. Never taken from a client.
pub const ARG: &str = "rubylightSteamAccount";
/// How long after a failed change the account goes back, and how long after a refused try the next.
const RETRY: Duration = Duration::from_secs(60);
const AFTER_FAILURE: Duration = Duration::from_secs(5);
/// A stream lets go of its keys and buttons as it ends, which Windows counts as input.
const STREAM_ENDS: Duration = Duration::from_secs(5);
/// How long an answer about downloads holds: it reads every manifest.
const DOWNLOADS: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Inner {
    note: Option<Note>,
    /// When a client last streamed or was about to.
    streamed: Option<Instant>,
    /// The PC as the latest launch found it.
    launch: Option<Quiet>,
    /// Why the latest launch's game starts without its account, for its device.
    kept: Option<String>,
    tried: Option<Instant>,
}

/// How long the PC had not been touched and nobody had streamed, at one moment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Quiet {
    input: Option<Duration>,
    stream: Option<Duration>,
}

/// What the host remembers about the change, with the note as it is on disk.
#[derive(Default)]
pub struct Keeper {
    inner: Mutex<Inner>,
}

fn untouched_for() -> Option<Duration> {
    butterpollo_win_io::wake::idle_seconds()
        .ok()
        .map(|seconds| Duration::from_secs(seconds.into()))
}

impl Keeper {
    pub fn load(directory: &Path) -> Self {
        let note = std::fs::read(directory.join(NOTE_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Self {
            inner: Mutex::new(Inner {
                note,
                ..Default::default()
            }),
        }
    }
    fn locked(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// A client streams or is about to.
    pub fn streaming(&self) {
        self.locked().streamed = Some(Instant::now());
    }
    fn quiet(&self) -> Quiet {
        Quiet {
            input: untouched_for(),
            stream: self
                .locked()
                .streamed
                .map(|at| at.elapsed().saturating_sub(STREAM_ENDS)),
        }
    }
    /// A launch begins. Who is at the PC is asked now: the launch itself soon counts as a stream,
    /// and it wakes the display with a mouse move.
    pub fn launching(&self) {
        let quiet = self.quiet();
        let mut inner = self.locked();
        inner.launch = Some(quiet);
        inner.kept = None;
    }
    /// What the device of this launch is told, once.
    pub fn kept(&self) -> Option<String> {
        self.locked().kept.take()
    }
    /// When the account from before is due to come back; none while nothing is to be put back.
    pub fn due(&self, returns: bool) -> Option<Instant> {
        let inner = self.locked();
        let note = inner.note.as_ref()?;
        if !note.failed && !returns {
            return None;
        }
        let wait = if note.failed {
            AFTER_FAILURE
        } else {
            RETURN_AFTER
        };
        let quiet = inner.streamed.map(|at| at + wait);
        let retry = inner.tried.map(|at| at + RETRY);
        Some(
            [quiet, retry]
                .into_iter()
                .flatten()
                .max()
                .unwrap_or_else(Instant::now),
        )
    }
}

/// The real PC. Made for one change.
struct Host<'a> {
    h: &'a Shared,
    root: PathBuf,
    quiet: Quiet,
    /// The launching device, for the line on its connecting screen.
    device: Option<&'a str>,
    cancel: Option<&'a CommandCancellation>,
    began: Instant,
    downloads: Option<(Instant, bool)>,
}

impl<'a> Host<'a> {
    fn new(
        h: &'a Shared,
        quiet: Quiet,
        device: Option<&'a str>,
        cancel: Option<&'a CommandCancellation>,
    ) -> Option<Self> {
        Some(Self {
            h,
            root: account::installation()?,
            quiet,
            device,
            cancel,
            began: Instant::now(),
            downloads: None,
        })
    }
    fn steam(&self, argument: &str) -> bool {
        let started = Process::spawn_detached(
            &self.root.join("steam.exe"),
            &[argument.into()],
            Target::User { elevated: false },
        );
        if let Err(error) = &started {
            tracing::warn!(%error, argument, "Steam could not be asked");
        }
        started.is_ok()
    }
    fn say(&self) {
        if let Some(device) = self.device {
            self.h.notes.steam_account(device);
        }
    }
    fn downloading(&mut self) -> bool {
        if let Some((at, downloading)) = self.downloads
            && at.elapsed() < DOWNLOADS
        {
            return downloading;
        }
        let root = std::slice::from_ref(&self.root);
        let downloading = steam::downloading(root);
        self.downloads = Some((Instant::now(), downloading));
        downloading
    }
    /// Whether another device streams or is about to: whoever plays there may play through Steam
    /// without its saying so, in a co-op or background game.
    fn others_stream(&self) -> bool {
        let other = |launch: &butterpollo_session::session::Launch| {
            launch.role == butterpollo_session::session::Role::Stream
                && Some(launch.client.uuid.as_str()) != self.device
        };
        let sessions = self.h.sessions.lock().unwrap();
        sessions.pending.values().any(|p| p.live() && other(p))
            || sessions
                .active
                .values()
                .any(|s| !s.stopping() && other(&s.launch))
    }
    fn person(&self, processes: &[steam::Process]) -> bool {
        let window = butterpollo_win_io::window_list::visible()
            .iter()
            .any(|window| {
                !window.minimized
                    && !window.cloaked
                    && processes.iter().any(|process| {
                        process.pid == window.pid && launcher_of(&process.name) == Some("steam")
                    })
            });
        self.others_stream()
            || switch::person_uses_steam(window, self.quiet.input, self.quiet.stream)
    }
}

impl Pc for Host<'_> {
    fn look(&mut self) -> Look {
        let Ok(processes) = crate::process::session_processes() else {
            // Not knowing is no reason to close anything.
            return Look {
                client: Client::Starting,
                game: false,
                download: false,
                person: false,
            };
        };
        let client = account::client(&processes);
        let up = matches!(client, Client::SignedIn(_) | Client::SignedOut);
        Look {
            client,
            game: up && account::game_runs(),
            download: up && self.downloading(),
            person: up && self.person(&processes),
        }
    }
    fn list(&mut self) -> Option<String> {
        account::list(&self.root)
    }
    fn choice(&mut self) -> Choice {
        Choice {
            login: account::automatic(),
        }
    }
    fn set(&mut self, choice: &Choice, list: &str) -> bool {
        match account::choose(&self.root, &choice.login, list) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(error = %format!("{error:#}"), "the Steam account could not be chosen");
                false
            }
        }
    }
    fn close(&mut self) -> bool {
        self.say();
        self.steam("-shutdown")
    }
    fn start(&mut self) -> bool {
        self.say();
        self.steam("-silent")
    }
    fn note(&mut self, note: Option<&Note>) -> bool {
        let path = self.h.directory.join(NOTE_FILE);
        let written = match note {
            Some(note) => serde_json::to_vec(note)
                .map_err(anyhow::Error::from)
                .and_then(|bytes| butterpollo_session::state::atomic_write(&path, &bytes)),
            None => match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
                _ => Ok(()),
            },
        };
        if let Err(error) = &written {
            tracing::warn!(%error, "the note about the Steam account could not be saved");
        }
        self.h.steam_account.locked().note = note.cloned();
        written.is_ok()
    }
    fn wait(&mut self) -> bool {
        std::thread::sleep(STEP);
        !self.cancel.is_some_and(CommandCancellation::requested)
            && !self.h.stop.load(std::sync::atomic::Ordering::Acquire)
    }
    fn clock(&self) -> Duration {
        self.began.elapsed()
    }
}

/// The account of a launch: the host's own argument, or the console's settings for one without.
fn wanted(args: &HashMap<String, String>, config: &Config) -> Option<u64> {
    accounts::parse_setting(
        args.get(ARG)
            .map_or_else(|| config.get("steam_account", ""), String::as_str),
    )
}

/// Before `app` starts: the account chosen for this launch is signed in to Steam, or Steam is as it
/// was and the device is told why ([`Keeper::kept`]). The launch fails only while Steam is still in
/// an account this host changed to for another device. Nothing happens for an app that does not go
/// through Steam, and nothing at all while no account is chosen and none waits to come back.
pub fn before_launch(
    h: &Shared,
    app: &App,
    args: &HashMap<String, String>,
    config: &Config,
    background: bool,
) -> Result<()> {
    let wanted = wanted(args, config);
    let returns = config.steam_account_return();
    let note = h.steam_account.locked().note.clone();
    let waits = note.filter(|note| note.failed || returns);
    if background
        || (wanted.is_none() && waits.is_none())
        || !steam::launched_through_steam(&serde_json::to_value(app)?)
    {
        return Ok(());
    }
    let device = args.get("clientUuid").map(String::as_str);
    let cancel = h.launch_cancellation();
    // An app that waited for someone to sign in to Windows starts without a launch of its own.
    let quiet = h.steam_account.locked().launch.take();
    let quiet = quiet.unwrap_or_else(|| h.steam_account.quiet());
    let keep = |why: Refusal| h.steam_account.locked().kept = Some(why.kept());
    let Some(mut pc) = Host::new(h, quiet, device, cancel.as_deref()) else {
        if wanted.is_some() {
            keep(Refusal::NotInstalled);
        }
        return Ok(());
    };
    /// The line on the connecting screen goes with the change, however it ends.
    struct Said<'a>(&'a Shared);
    impl Drop for Said<'_> {
        fn drop(&mut self) {
            self.0.notes.steam_account_done();
        }
    }
    let _said = Said(h);
    let began = Instant::now();
    let outcome = switch::for_launch(&mut pc, wanted, waits);
    let ms = began.elapsed().as_millis() as u64;
    let unfinished = h
        .steam_account
        .locked()
        .note
        .as_ref()
        .is_some_and(|note| note.failed);
    if unfinished {
        h.steam_account.locked().tried = None;
        // The maintenance loop may rest: it puts an unfinished change right.
        h.maintain_wake().notify_one();
    }
    if h.launch_stopped() {
        bail!(crate::process::LAUNCH_STOPPED);
    }
    match outcome {
        Ok(Launch::Ready(ready)) => {
            if wanted.is_some() && !returns {
                // Without a return there is nothing to remember.
                pc.note(None);
            }
            let changed = ready == Ready::Changed;
            tracing::info!(changed, ms, "Steam account checked before the launch");
        }
        Ok(Launch::Kept(why)) => {
            tracing::warn!(
                ?why,
                ms,
                "the game starts without the Steam account of its device"
            );
            keep(why);
        }
        Err(why) => {
            tracing::warn!(?why, ms, "Steam is still in another device's account");
            bail!(why.refused());
        }
    }
    Ok(())
}

/// When [`tick`] has something to do; none while nothing waits to come back.
pub fn due(h: &Shared) -> Option<Instant> {
    h.steam_account.locked().note.as_ref()?;
    let returns = h.config.read().unwrap().steam_account_return();
    h.steam_account.due(returns)
}

/// Puts the account from before back when that is due. From the maintenance loop, off its thread.
pub fn tick(h: &Shared) {
    if !due(h).is_some_and(|at| at <= Instant::now()) {
        return;
    }
    // A launch goes first; it looks at the note itself.
    let Ok(_transition) = h.launch_transition.try_lock() else {
        return;
    };
    if crate::updater::streaming(h) || h.current_app.lock().unwrap().is_some() {
        h.steam_account.streaming();
        return;
    }
    let Some(note) = h.steam_account.locked().note.clone() else {
        return;
    };
    h.steam_account.locked().tried = Some(Instant::now());
    let Some(mut pc) = Host::new(h, h.steam_account.quiet(), None, None) else {
        return;
    };
    match switch::put_back(&mut pc, &note) {
        Ok(returned) => tracing::info!(?returned, "the Steam account from before the stream"),
        Err(why) => tracing::debug!(?why, "the Steam account from before waits"),
    }
}

/// `/api/steam/accounts`, for the console alone: the accounts Steam remembers on this PC.
pub fn list() -> Value {
    let answer = |accounts: Vec<Value>, problem: Option<&str>| json!({"status": true, "accounts": accounts, "problem": problem});
    let Some(root) = account::installation() else {
        return answer(vec![], Some("Steam was not found on this PC."));
    };
    let read = account::list(&root).and_then(|text| accounts::accounts(&text).ok());
    let Some(read) = read else {
        return answer(
            vec![],
            Some("Steam's list of accounts could not be read. Start Steam on this PC once."),
        );
    };
    let signed_in = match crate::process::session_processes().map(|list| account::client(&list)) {
        Ok(Client::SignedIn(number)) => Some(number),
        _ => None,
    };
    answer(
        read.iter()
            .map(|account| {
                json!({
                    // As `steam_account` stores it.
                    "id": accounts::setting(account.id),
                    "name": account.name,
                    "login": account.login,
                    "remembered": account.remembered,
                    "signed_in": signed_in == Some(number(account.id)),
                })
            })
            .collect(),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIA: &str = "steam:76561197960266729";

    fn note(failed: bool) -> Note {
        Note {
            before: None,
            to: accounts::parse_setting(MIA).unwrap(),
            ran: true,
            failed,
        }
    }

    #[test]
    fn a_launch_takes_its_own_account_before_the_hosts() {
        let host = Config::parse(&format!("steam_account = {MIA}\n")).unwrap();
        let none = Config::default();
        let id = accounts::parse_setting(MIA);
        assert!(id.is_some());
        assert_eq!(wanted(&HashMap::new(), &none), None);
        assert_eq!(wanted(&HashMap::new(), &host), id);
        let args = |value: &str| HashMap::from([(ARG.to_owned(), value.to_owned())]);
        assert_eq!(wanted(&args(MIA), &none), id);
        assert_eq!(
            wanted(&args(accounts::NONE), &host),
            None,
            "none for this device"
        );
    }

    #[test]
    fn nothing_is_due_without_a_note_and_a_return_waits_for_the_last_stream() {
        let keeper = Keeper::default();
        assert_eq!(keeper.due(true), None);
        keeper.locked().note = Some(note(false));
        assert_eq!(keeper.due(false), None, "the owner wants no return");
        keeper.streaming();
        let ended = keeper.locked().streamed.unwrap();
        assert_eq!(keeper.due(true), Some(ended + RETURN_AFTER));
        // A change that failed goes back soon, whatever the owner chose.
        keeper.locked().note = Some(note(true));
        assert_eq!(keeper.due(false), Some(ended + AFTER_FAILURE));
        // A refused try is not repeated at once.
        keeper.locked().tried = Some(ended);
        assert_eq!(keeper.due(false), Some(ended + RETRY));
    }

    #[test]
    fn who_is_at_the_pc_is_asked_before_the_launch_counts_as_a_stream() {
        let keeper = Keeper::default();
        keeper.launching();
        keeper.streaming();
        assert_eq!(keeper.locked().launch.unwrap().stream, None);
        assert_eq!(keeper.quiet().stream, Some(Duration::ZERO));
    }

    #[test]
    fn a_device_is_told_once_and_only_about_its_own_launch() {
        let keeper = Keeper::default();
        keeper.locked().kept = Some("kept".into());
        assert_eq!(keeper.kept().as_deref(), Some("kept"));
        assert_eq!(keeper.kept(), None);
        // One whose launch failed later is not told to the next device.
        keeper.locked().kept = Some("kept".into());
        keeper.launching();
        assert_eq!(keeper.kept(), None);
    }

    #[test]
    fn the_note_survives_a_restart_of_the_host_and_a_damaged_one_is_none() {
        let folder = tempfile::tempdir().unwrap();
        assert!(Keeper::load(folder.path()).locked().note.is_none());
        let path = folder.path().join(NOTE_FILE);
        std::fs::write(&path, serde_json::to_vec(&note(true)).unwrap()).unwrap();
        assert_eq!(Keeper::load(folder.path()).locked().note, Some(note(true)));
        assert!(Keeper::load(folder.path()).due(false).is_some());
        std::fs::write(&path, b"{").unwrap();
        assert!(Keeper::load(folder.path()).locked().note.is_none());
    }
}
