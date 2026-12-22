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
/// How long a launch may take to come to Steam. Later, who is at the PC is asked anew: a game that
/// waited for someone to sign in to Windows starts long after its launch.
const LAUNCHING: Duration = Duration::from_secs(120);

#[derive(Default)]
struct Inner {
    note: Option<Note>,
    /// When a client last streamed or was about to.
    streamed: Option<Instant>,
    /// The PC as the latest launch found it, and when.
    launch: Option<(Instant, Quiet)>,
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
        inner.launch = Some((Instant::now(), quiet));
        inner.kept = None;
    }
    /// Who was at the PC as the launch that is here `now` began. Good for that one alone.
    fn found(&self, now: Instant) -> Option<Quiet> {
        let (at, quiet) = self.locked().launch.take()?;
        (now.saturating_duration_since(at) < LAUNCHING).then_some(quiet)
    }
    /// What the device of this launch is told, once.
    pub fn kept(&self) -> Option<String> {
        self.locked().kept.take()
    }
    /// When the account from before is due to come back; none while nothing is to be put back.
    pub fn due(&self, returns: bool) -> Option<Instant> {
        let inner = self.locked();
        let note = inner.note.as_ref().filter(|note| note.due(returns))?;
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
        others_stream(self.h, self.device)
            || switch::person_uses_steam(window, self.quiet.input, self.quiet.stream)
    }
}

/// Whether another device than this one streams or is about to: whoever plays there may play
/// through Steam without its saying so, in a co-op or background game.
fn others_stream(h: &Shared, device: Option<&str>) -> bool {
    let other = |launch: &butterpollo_session::session::Launch| {
        launch.role == butterpollo_session::session::Role::Stream
            && Some(launch.client.uuid.as_str()) != device
    };
    let sessions = h.sessions.lock().unwrap();
    sessions.pending.values().any(|p| p.live() && other(p))
        || sessions
            .active
            .values()
            .any(|s| !s.stopping() && other(&s.launch))
}

/// Writes the note to disk, or removes it there. The host goes by it even when that failed.
fn keep_note(h: &Shared, note: Option<&Note>) -> bool {
    let path = h.directory.join(NOTE_FILE);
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
    h.steam_account.locked().note = note.cloned();
    written.is_ok()
}

impl Pc for Host<'_> {
    fn user(&mut self) -> Option<String> {
        account::user()
    }
    fn look(&mut self) -> Look {
        let Ok(processes) = crate::process::session_processes() else {
            // Not knowing is no reason to close anything.
            return Look {
                client: Client::Starting,
                game: None,
                download: false,
                person: false,
            };
        };
        let client = account::client(&processes);
        let up = matches!(client, Client::SignedIn(_) | Client::SignedOut);
        Look {
            client,
            game: if up { account::game_runs() } else { None },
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
        keep_note(self.h, note)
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

/// The account of a launch: the host's own argument, or for a start in the console the game's
/// setting and then the host's.
fn wanted(app: &App, args: &HashMap<String, String>, config: &Config) -> Option<u64> {
    let of_app = || {
        app.extra
            .get("config-overrides")
            .and_then(|overrides| overrides.get("steam_account"))
            .and_then(Value::as_str)
            .filter(|value| !value.is_empty())
    };
    accounts::parse_setting(
        args.get(ARG)
            .map(String::as_str)
            .or_else(of_app)
            .unwrap_or_else(|| config.get("steam_account", "")),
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
    let device = args.get("clientUuid").map(String::as_str);
    let cancel = h.launch_cancellation();
    before_launch_on(h, app, args, config, background, |quiet| {
        Host::new(h, quiet, device, cancel.as_deref())
    })
}

/// [`before_launch`] on the PC that `pc` makes, none without Steam. It is asked for only when
/// Steam matters to this launch.
fn before_launch_on<P: Pc>(
    h: &Shared,
    app: &App,
    args: &HashMap<String, String>,
    config: &Config,
    background: bool,
    pc: impl FnOnce(Quiet) -> Option<P>,
) -> Result<()> {
    // Used up by this launch even when Steam does not matter to it: never by a later one.
    let quiet = h.steam_account.found(Instant::now());
    let wanted = wanted(app, args, config);
    // Also with the return turned off: it says whose account Steam is in.
    let stands = h.steam_account.locked().note.clone();
    if background
        || (wanted.is_none() && stands.is_none())
        || !steam::launched_through_steam(&serde_json::to_value(app)?)
    {
        return Ok(());
    }
    let quiet = quiet.unwrap_or_else(|| h.steam_account.quiet());
    let keep = |why: Refusal| h.steam_account.locked().kept = Some(why.kept());
    let Some(mut pc) = pc(quiet) else {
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
    let outcome = switch::for_launch(&mut pc, wanted, stands);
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
            tracing::warn!(?why, ms, "Steam is not back in the account it had");
            bail!(why.text());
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
    tick_on(h, |quiet| Host::new(h, quiet, None, None));
}

fn tick_on<P: Pc>(h: &Shared, pc: impl FnOnce(Quiet) -> Option<P>) {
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
    let Some(mut pc) = pc(h.steam_account.quiet()) else {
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
    use crate::state::test_support::Fixture;
    use butterpollo_session::session::Role;

    const MIA: &str = "steam:76561197960266729";
    const DAD: &str = "steam:76561197960266730";
    /// Not in Steam's list.
    const TOM: &str = "steam:76561197960266731";
    const USER: &str = "S-1-5-21-1-2-3-1001";
    const LIST: &str = "\"users\"\n{\n\t\"76561197960266729\"\n\t{\n\t\t\"AccountName\"\t\t\"mia\"\n\t\t\"PersonaName\"\t\t\"Mia\"\n\t\t\"RememberPassword\"\t\t\"1\"\n\t}\n\t\"76561197960266730\"\n\t{\n\t\t\"AccountName\"\t\t\"dad\"\n\t\t\"PersonaName\"\t\t\"Dad\"\n\t\t\"RememberPassword\"\t\t\"1\"\n\t}\n}\n";

    fn note(failed: bool) -> Note {
        Note {
            user: USER.into(),
            before: None,
            to: accounts::parse_setting(MIA).unwrap(),
            ran: true,
            failed,
            closing: 0,
            returned: 0,
        }
    }

    #[test]
    fn a_launch_takes_its_own_account_before_the_hosts() {
        let host = Config::parse(&format!("steam_account = {MIA}\n")).unwrap();
        let none = Config::default();
        let id = accounts::parse_setting(MIA);
        assert!(id.is_some());
        let game = steam_game();
        assert_eq!(wanted(&game, &HashMap::new(), &none), None);
        assert_eq!(wanted(&game, &HashMap::new(), &host), id);
        // Started in the console: the game's own account.
        let mut dads = steam_game();
        let own = json!({"steam_account": DAD});
        dads.extra.insert("config-overrides".into(), own);
        let dad = accounts::parse_setting(DAD);
        assert_eq!(wanted(&dads, &HashMap::new(), &host), dad);
        let args = |value: &str| HashMap::from([(ARG.to_owned(), value.to_owned())]);
        assert_eq!(wanted(&dads, &args(MIA), &none), id);
        assert_eq!(
            wanted(&game, &args(accounts::NONE), &host),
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
        assert_eq!(keeper.found(Instant::now()).unwrap().stream, None);
        assert_eq!(keeper.quiet().stream, Some(Duration::ZERO));
        assert_eq!(keeper.found(Instant::now()), None, "for one launch only");
        // A game that waited hours for someone to sign in to Windows asks anew.
        keeper.launching();
        assert_eq!(keeper.found(Instant::now() + LAUNCHING), None);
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

    /// A Steam that does at once what it is asked to, across several launches.
    struct Fake {
        client: Client,
        login: String,
        list: String,
        game: bool,
        now: Duration,
        did: Vec<&'static str>,
    }
    impl Fake {
        fn is(&self, account: &str) -> bool {
            self.client == signed_in(account)
        }
    }
    fn signed_in(account: &str) -> Client {
        Client::SignedIn(number(accounts::parse_setting(account).unwrap()))
    }
    /// Dad's Steam, with nobody there.
    fn dads() -> Fake {
        Fake {
            client: signed_in(DAD),
            login: "dad".into(),
            list: LIST.into(),
            game: false,
            now: Duration::ZERO,
            did: vec![],
        }
    }
    /// It, with the note where the host keeps it.
    struct On<'a>(&'a Shared, &'a mut Fake);
    impl Pc for On<'_> {
        fn user(&mut self) -> Option<String> {
            Some(USER.into())
        }
        fn look(&mut self) -> Look {
            Look {
                client: self.1.client,
                game: Some(self.1.game),
                download: false,
                person: false,
            }
        }
        fn list(&mut self) -> Option<String> {
            Some(self.1.list.clone())
        }
        fn choice(&mut self) -> Choice {
            Choice {
                login: self.1.login.clone(),
            }
        }
        fn set(&mut self, choice: &Choice, list: &str) -> bool {
            self.1.login = choice.login.clone();
            self.1.list = list.into();
            true
        }
        fn close(&mut self) -> bool {
            self.1.did.push("close");
            self.1.client = Client::Closed;
            true
        }
        fn start(&mut self) -> bool {
            self.1.did.push("start");
            let known = accounts::accounts(&self.1.list).unwrap();
            self.1.client = known
                .iter()
                .find(|account| account.login == self.1.login)
                .map_or(Client::SignedOut, |account| {
                    Client::SignedIn(number(account.id))
                });
            true
        }
        fn note(&mut self, note: Option<&Note>) -> bool {
            keep_note(self.0, note)
        }
        fn wait(&mut self) -> bool {
            self.1.now += STEP;
            true
        }
        fn clock(&self) -> Duration {
            self.1.now
        }
    }

    fn steam_game() -> App {
        serde_json::from_value(json!({"name": "Game", "cmd": "steam://rungameid/570"})).unwrap()
    }
    fn config(returns: bool) -> Config {
        Config::parse(&format!("steam_account_return = {returns}\n")).unwrap()
    }
    /// A device with this account, empty for none, starts a Steam game.
    fn launch(h: &Shared, steam: &mut Fake, account: &str, returns: bool) -> Result<()> {
        let args = HashMap::from([
            (ARG.to_owned(), account.to_owned()),
            ("clientUuid".to_owned(), "device".to_owned()),
        ]);
        h.steam_account.launching();
        before_launch_on(h, &steam_game(), &args, &config(returns), false, |_| {
            Some(On(h, steam))
        })
    }
    fn no_steam(_: Quiet) -> Option<On<'static>> {
        panic!("Steam is not looked for")
    }

    #[test]
    fn off_or_not_through_steam_nothing_is_looked_at_and_the_picture_is_used_up() {
        let f = Fixture::new();
        let h = &f.host;
        let other: App =
            serde_json::from_value(json!({"name": "Game", "cmd": "game.exe"})).unwrap();
        for (app, account, background) in [
            (steam_game(), "", false),
            (other, MIA, false),
            (steam_game(), MIA, true),
        ] {
            let args = HashMap::from([(ARG.to_owned(), account.to_owned())]);
            h.steam_account.launching();
            before_launch_on(h, &app, &args, &config(true), background, no_steam).unwrap();
            assert_eq!(h.steam_account.found(Instant::now()), None);
            assert_eq!(h.steam_account.kept(), None);
        }
        assert_eq!(due(h), None);
        tick_on(h, no_steam);
    }

    #[test]
    fn with_the_return_off_the_host_still_knows_whose_account_steam_is_in() {
        let f = Fixture::new();
        let h = &f.host;
        h.config
            .write()
            .unwrap()
            .values
            .insert("steam_account_return".into(), "false".into());
        // A device without an account, and one whose account Steam does not know.
        for account in ["", TOM] {
            let mut steam = dads();
            launch(h, &mut steam, MIA, false).unwrap();
            assert!(steam.is(MIA));
            assert_eq!(due(h), None, "it does not go back by itself");
            tick_on(h, no_steam);
            assert!(Keeper::load(&h.directory).locked().note.is_some());

            // While her game runs, nobody else starts one with her saves.
            steam.game = true;
            let refused = launch(h, &mut steam, account, false).unwrap_err();
            assert!(refused.to_string().contains("goes first"), "{refused}");
            assert!(steam.is(MIA));

            steam.game = false;
            launch(h, &mut steam, account, false).unwrap();
            assert!(steam.is(DAD));
            assert_eq!(h.steam_account.kept().is_some(), account == TOM);
            assert!(h.steam_account.locked().note.is_none());
            assert!(!h.directory.join(NOTE_FILE).exists());
        }
    }

    #[test]
    fn dad_comes_back_by_himself_once_nobody_streams() {
        let f = Fixture::new();
        let h = &f.host;
        let mut steam = dads();
        launch(h, &mut steam, MIA, true).unwrap();
        assert!(due(h).is_some());

        let session = f.session(f.client(0), Role::Stream);
        tick_on(h, no_steam);
        h.sessions.lock().unwrap().active.remove(&session.launch.id);
        // Two minutes after that stream.
        assert!(due(h).unwrap() > Instant::now() + RETURN_AFTER / 2);
        tick_on(h, no_steam);

        h.steam_account.locked().streamed = None;
        tick_on(h, |_| Some(On(h, &mut steam)));
        assert!(steam.is(DAD));
        assert_eq!(steam.did, ["close", "start", "close", "start"]);
        // A minute later he is seen, and that was it.
        assert!(due(h).unwrap() > Instant::now() + RETRY / 2);
        h.steam_account.locked().tried = None;
        tick_on(h, |_| Some(On(h, &mut steam)));
        assert_eq!(due(h), None);
        assert_eq!(steam.did.len(), 4);
    }

    #[test]
    fn only_another_devices_stream_counts_as_someone_playing() {
        let f = Fixture::new();
        let h = &f.host;
        assert!(!others_stream(h, None));
        let session = f.session(f.client(0), Role::Stream);
        let own = session.launch.client.uuid.as_str();
        assert!(!others_stream(h, Some(own)));
        assert!(others_stream(h, Some("another device")));
        assert!(others_stream(h, None));
    }
}
