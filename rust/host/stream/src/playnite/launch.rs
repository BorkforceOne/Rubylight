//! Playnite game and fullscreen launcher worker, pipe monitoring, and window focus.

use super::launch_state::{ExitGrace, GameWatch, LaunchState, Phase, START_TIMEOUT};
use super::plugin::{Connector, installed_plugin, plugin_present, update_plugin};
use crate::state::Shared;
use anyhow::{Context, Result, ensure};
use butterpollo_session::game_settings::Watched;
use butterpollo_session::playnite::{self, Settings};
use butterpollo_session::steam::Tracker;
use butterpollo_win_io::playnite::Pipe;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

mod fallback;

/// A Playnite game or fullscreen menu started for a stream.
pub struct Launch {
    /// Only switch back a desktop session we actually borrowed.
    menu: Option<Menu>,
    state: Arc<Mutex<LaunchState>>,
    stop: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    baseline: Vec<butterpollo_session::steam::Process>,
    baseline_set: Arc<HashSet<(u32, u64)>>,
}
impl Launch {
    /// Start a game, or the fullscreen menu without an id, with the
    /// stream's environment. A background stream's game is never brought to
    /// the front. `watch`: the game's settings files were swapped, so its
    /// processes are found for them ([`Self::take_game_processes`]).
    pub fn start(
        h: &Shared,
        id: Option<&str>,
        environment: &BTreeMap<String, String>,
        background: bool,
        watch: bool,
    ) -> Result<Self> {
        let fullscreen = id.is_none();
        let id = id
            .map(uuid::Uuid::parse_str)
            .transpose()
            .context("Playnite launch failed: invalid game ID")?
            .map(|id| id.to_string())
            .unwrap_or_default();
        let program = butterpollo_win_io::playnite::install_dir(&h.directory)
            .and_then(|dir| butterpollo_win_io::playnite::executable(&dir))
            .context("Playnite launch failed: no Desktop or Fullscreen executable found; open Playnite once or repair its installation")?;
        tracing::info!(id, fullscreen, executable = %program.display(), running = butterpollo_win_io::playnite::running().is_some(), "Playnite launch prepared");
        // The menu works on its own. Never install a plugin to open it.
        let connector = if fullscreen {
            if installed_plugin(h).is_some_and(|path| plugin_present(&path)) {
                Connector::Script
            } else {
                Connector::Missing
            }
        } else {
            update_plugin(h)
        };
        let mut settings = Settings::from_config(&h.config.read().unwrap());
        if background {
            settings.focus_attempts = 0;
        }
        let baseline = butterpollo_win_io::playnite::session_processes()
            .context("checking which games were already running before launching Playnite")?;
        let baseline_set: Arc<HashSet<(u32, u64)>> =
            Arc::new(baseline.iter().map(|p| (p.pid, p.started)).collect());
        let menu = fullscreen.then(|| Menu {
            program: program.clone(),
            restore_desktop: baseline
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case("Playnite.DesktopApp.exe")),
        });
        let state = Arc::new(Mutex::new(LaunchState {
            fullscreen,
            exit_grace: ExitGrace(settings.exit_wait),
            watch: watch.then(|| GameWatch::new(&baseline, Instant::now())),
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let worker = {
            let (state, stop, baseline_set) = (state.clone(), stop.clone(), baseline_set.clone());
            let direct = Tracker::new(&baseline, "", Duration::ZERO);
            let (id, environment) = (id.to_owned(), environment.clone());
            std::thread::Builder::new()
                .name("playnite-launch".into())
                .spawn(move || {
                    run(
                        &program,
                        &id,
                        &environment,
                        &state,
                        &stop,
                        &baseline_set,
                        direct,
                        connector,
                        &settings,
                    )
                })
                .context("starting the Playnite launch worker")?
        };
        Ok(Self {
            menu,
            state,
            stop,
            worker: Some(worker),
            baseline,
            baseline_set,
        })
    }
    /// Whether Playnite reported the game running, or already over: a launcher window is no
    /// longer standing in for it (`launcher_watch`).
    pub fn game_up(&self) -> bool {
        matches!(
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .phase,
            Phase::Running | Phase::Exited | Phase::Stopping
        )
    }
    /// Whether Playnite reported the game stopped.
    pub fn finished(&self) -> bool {
        matches!(
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .phase,
            Phase::Exited | Phase::Stopping
        )
    }
    /// Game audio uses the connector's confirmed game path and excludes every
    /// process already present when this launch began. Menu/launcher processes
    /// are excluded by the same path policy used to follow game lifetime.
    /// Reads the worker's pre-scanned `tracked_audio` map so `current_app` is never held
    /// across per-process `OpenProcess`/`QueryFullProcessImageNameW` syscalls.
    pub fn audio_processes(
        &self,
        processes: &[butterpollo_session::steam::Process],
    ) -> Result<BTreeMap<u32, u64>> {
        let (folder, exe, cached) = {
            let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            ensure!(
                state.phase == Phase::Running && state.has_process_hint(),
                "Playnite has not identified the running game's executable yet"
            );
            let cached = state
                .tracked_audio_ready
                .then(|| state.tracked_audio.clone());
            (state.process_folder().to_owned(), state.exe.clone(), cached)
        };
        if let Some(tracked) = cached {
            let live: HashSet<(u32, u64)> = processes.iter().map(|p| (p.pid, p.started)).collect();
            return Ok(tracked
                .into_iter()
                .filter(|&(pid, started)| live.contains(&(pid, started)))
                .collect());
        }
        Ok(processes
            .iter()
            .filter(|p| p.started != 0 && !self.baseline_set.contains(&(p.pid, p.started)))
            .filter(|p| {
                butterpollo_win_io::process::image_path(p.pid)
                    .is_some_and(|path| playnite::game_process(&path, &folder, &exe))
            })
            .map(|p| (p.pid, p.started))
            .collect())
    }
    /// The game's processes found since the last call, for its swapped
    /// settings files. The launch's worker looks for them, so that the caller
    /// (the stream's thread, with the app held) reads no process list. None
    /// are found for a game started without the plugin, or one whose folder
    /// Playnite does not know.
    pub fn take_game_processes(&self) -> Vec<Watched> {
        std::mem::take(
            &mut self
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .game_processes,
        )
    }
    /// A launch whose worker found `processes`.
    #[cfg(test)]
    pub fn with_game_processes(processes: Vec<Watched>) -> Self {
        Self {
            state: Arc::new(Mutex::new(LaunchState {
                phase: Phase::Running,
                game_processes: processes,
                ..Default::default()
            })),
            stop: Arc::new(AtomicBool::new(false)),
            menu: None,
            worker: None,
            baseline: Vec::new(),
            baseline_set: Arc::default(),
        }
    }
    #[cfg(test)]
    pub(crate) fn from_game_started(
        id: &str,
        line: &str,
        library: bool,
        baseline: Vec<butterpollo_session::steam::Process>,
    ) -> Self {
        let mut launch = Self::with_game_processes(Vec::new());
        launch.baseline_set = Arc::new(baseline.iter().map(|p| (p.pid, p.started)).collect());
        launch.baseline = baseline;
        let mut state = LaunchState {
            fullscreen: id.is_empty(),
            ..Default::default()
        };
        if library {
            state.phase = Phase::Untracked;
            assert!(state.library_start(id, playnite::parse(line)));
        } else {
            state.status(id, playnite::parse(line));
        }
        *launch.state.lock().unwrap() = state;
        launch
    }
    /// The game's folder, once Playnite has reported it.
    pub fn folder(&self) -> impl Fn() -> Option<String> + Send + 'static {
        let state = self.state.clone();
        move || {
            Some(
                state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .install_dir
                    .clone(),
            )
            .filter(|f| !f.is_empty())
        }
    }
    /// End the game: close the windows of the processes started in its
    /// folder or matching its executable since the launch, then end them.
    pub fn stop(mut self, timeout: Duration) {
        self.stop_worker();
        self.stop_game(timeout);
        if let Some(menu) = &self.menu {
            menu.close(timeout);
        }
    }

    fn stop_game(&self, timeout: Duration) {
        let (install_dir, exe, observed) = {
            let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if state.phase == Phase::Exited {
                return;
            }
            if !state.has_process_hint() {
                if !state.game_id.is_empty() {
                    tracing::warn!(
                        "Playnite did not identify a game folder or executable, so the game may stay open"
                    );
                }
                return;
            }
            (
                state.process_folder().to_owned(),
                state.exe.clone(),
                state.tracked_audio.clone(),
            )
        };
        let now = match butterpollo_win_io::playnite::session_processes() {
            Ok(processes) => processes,
            Err(error) => {
                tracing::warn!(%error, "could not check which Playnite processes to close");
                return;
            }
        };
        // A local File action can name one executable in a folder shared by
        // several games. Prefer that program and its children over the folder.
        let mut game = Tracker::new(&self.baseline, &install_dir, Duration::ZERO);
        if install_dir.is_empty() {
            game.tracked = observed;
            for p in &now {
                if p.started != 0
                    && !self.baseline_set.contains(&(p.pid, p.started))
                    && butterpollo_win_io::process::image_path(p.pid)
                        .is_some_and(|path| playnite::game_process(&path, "", &exe))
                {
                    game.seed(p.pid, p.started, &exe);
                }
            }
            game.update(&now, |_| None);
        } else if Path::new(&install_dir).is_absolute()
            && Path::new(&install_dir).parent().is_some()
        {
            game.update(&now, butterpollo_win_io::process::image_path);
        }
        if !game.tracked.is_empty() {
            butterpollo_win_io::process::stop_processes(&game.tracked, timeout);
        }
    }

    fn stop_worker(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Drop for Launch {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

struct ProcessPoll {
    processes: Vec<butterpollo_session::steam::Process>,
    alive: Option<bool>,
    matched: BTreeMap<u32, u64>,
    fullscreen_running: bool,
}

fn enumerate_for_poll_cached(
    check_game: bool,
    install_dir: &str,
    exe: &str,
    baseline: &HashSet<(u32, u64)>,
    cache: &mut HashMap<(u32, u64), bool>,
    session_processes: impl FnOnce() -> Result<Vec<butterpollo_session::steam::Process>>,
    mut image_path: impl FnMut(u32) -> Option<String>,
) -> Result<ProcessPoll> {
    let processes = session_processes()?;
    let mut matched = BTreeMap::new();
    let alive = if check_game {
        let live: HashSet<(u32, u64)> = processes.iter().map(|p| (p.pid, p.started)).collect();
        cache.retain(|key, _| live.contains(key));
        for p in &processes {
            if p.started == 0 || baseline.contains(&(p.pid, p.started)) {
                continue;
            }
            let key = (p.pid, p.started);
            let is_game = match cache.get(&key).copied() {
                Some(hit) => hit,
                None => {
                    let Some(path) = image_path(p.pid) else {
                        continue;
                    };
                    let hit = playnite::game_process(&path, install_dir, exe);
                    cache.insert(key, hit);
                    hit
                }
            };
            if is_game {
                matched.insert(p.pid, p.started);
            }
        }
        Some(!matched.is_empty())
    } else {
        None
    };
    let fullscreen_running = processes
        .iter()
        .any(|p| p.name.eq_ignore_ascii_case("Playnite.FullscreenApp.exe"));
    Ok(ProcessPoll {
        processes,
        alive,
        matched,
        fullscreen_running,
    })
}

#[cfg(test)]
fn enumerate_for_poll(
    check_game: bool,
    install_dir: &str,
    exe: &str,
    session_processes: impl FnOnce() -> Result<Vec<butterpollo_session::steam::Process>>,
    image_path: impl FnMut(u32) -> Option<String>,
) -> Result<ProcessPoll> {
    let baseline = HashSet::new();
    let mut cache = HashMap::new();
    enumerate_for_poll_cached(
        check_game,
        install_dir,
        exe,
        &baseline,
        &mut cache,
        session_processes,
        image_path,
    )
}

fn start_plugin(
    program: &Path,
    id: &str,
    environment: &BTreeMap<String, String>,
    state: &Mutex<LaunchState>,
    stop: &AtomicBool,
    hello: &Value,
    command: &Value,
) -> Option<Pipe> {
    if butterpollo_win_io::playnite::running().is_none()
        && let Err(error) = butterpollo_win_io::playnite::launch(program, &[], environment)
    {
        tracing::error!(id, error = %format!("{error:#}"), "Playnite startup failed");
        state.lock().unwrap_or_else(PoisonError::into_inner).phase = Phase::Exited;
        return None;
    }
    let opened = Instant::now();
    let deadline = opened + START_TIMEOUT;
    let mut attempts = 0;
    let pipe = loop {
        if stop.load(Ordering::Acquire) {
            return None;
        }
        attempts += 1;
        match Pipe::connect_cancellable(hello, stop) {
            Ok(pipe) => {
                tracing::debug!(
                    id,
                    attempts,
                    elapsed_ms = opened.elapsed().as_millis(),
                    "Playnite launch pipe connected"
                );
                break pipe;
            }
            Err(error) if Instant::now() >= deadline => {
                if stop.load(Ordering::Acquire) {
                    return None;
                }
                tracing::warn!(id, attempts, elapsed_ms = opened.elapsed().as_millis(), error = %format!("{error:#}"), "the Playnite plugin is not available; starting the game without tracking it");
                fallback::launch(program, id, environment, state);
                return None;
            }
            Err(error) => {
                if attempts == 1 {
                    tracing::info!(id, error = %format!("{error:#}"), "waiting up to 120 seconds for the Playnite launch pipe");
                }
                for _ in 0..10 {
                    if stop.load(Ordering::Acquire) {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        }
    };
    if stop.load(Ordering::Acquire) {
        return None;
    }
    if let Err(error) = pipe.send(command) {
        if stop.load(Ordering::Acquire) {
            return None;
        }
        tracing::warn!(id, error = %format!("{error:#}"), "the Playnite launch request failed; trying the CLI fallback");
        fallback::launch(program, id, environment, state);
        return None;
    }
    tracing::info!(id, "asked Playnite to start the game");
    Some(pipe)
}

#[allow(clippy::too_many_arguments)]
fn run(
    program: &Path,
    id: &str,
    environment: &BTreeMap<String, String>,
    state: &Mutex<LaunchState>,
    stop: &AtomicBool,
    baseline: &HashSet<(u32, u64)>,
    mut direct: Tracker,
    connector: Connector,
    settings: &Settings,
) {
    if stop.load(Ordering::Acquire) {
        return;
    }
    let fullscreen = id.is_empty();
    let hello = json!({"type":"hello","role":"launcher","pid":std::process::id(),"mode":if fullscreen { "fullscreen" } else { "standard" },"gameId":id});
    let command = launch_command(id, environment);
    // Observe the menu immediately, even when a plugin on disk is disabled or still loading.
    // The reconnect path sends the environment once the fullscreen process has its own pipe.
    let mut pipe = if fullscreen {
        if let Err(error) =
            butterpollo_win_io::playnite::launch(program, &["--startfullscreen"], environment)
        {
            tracing::error!(error = %format!("{error:#}"), "Playnite fullscreen launch failed");
            state.lock().unwrap_or_else(PoisonError::into_inner).phase = Phase::Exited;
            return;
        }
        None
    } else if connector == Connector::Script {
        let Some(pipe) = start_plugin(program, id, environment, state, stop, &hello, &command)
        else {
            return;
        };
        Some(pipe)
    } else {
        if !fallback::launch(program, id, environment, state)
            || connector != Connector::Library
            || !fallback::confirm(id, state, stop)
        {
            return;
        }
        None
    };
    let requested = Instant::now();
    let mut checked = requested;
    let mut reconnect_at = requested;
    // What to bring to the front: the game (false) or the fullscreen menu.
    let mut focus: Option<(bool, playnite::Focus)> = None;
    let mut watch = state
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .watch
        .take();
    let mut poll_cache: HashMap<(u32, u64), bool> = HashMap::new();
    // The connection stays open for the stream: Playnite keeps the
    // stream's environment for the game until it closes.
    while !stop.load(Ordering::Acquire) {
        let message = match &pipe {
            Some(pipe) => pipe.lines.recv_timeout(Duration::from_millis(200)),
            None => {
                std::thread::sleep(Duration::from_millis(200));
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            }
        };
        match message {
            Ok(line) => {
                let mut guard = state.lock().unwrap_or_else(PoisonError::into_inner);
                guard.status(id, playnite::parse(&line));
                if matches!(guard.phase, Phase::Exited | Phase::Stopping) {
                    return;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                pipe = None;
                state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .disconnected();
                tracing::warn!(
                    id,
                    "the Playnite plugin closed the connection; game exit is unconfirmed"
                );
            }
        }
        let (should_check, check_game, install_dir, exe, reset) = {
            let mut guard = state.lock().unwrap_or_else(PoisonError::into_inner);
            if guard.start_timeout(requested.elapsed()) {
                tracing::warn!(
                    id,
                    fullscreen,
                    "Playnite did not confirm startup within 120 seconds; leaving the stream open for a slow launch or a Playnite dialog"
                );
            }
            let track_running = guard.phase == Phase::Running && guard.has_process_hint();
            let needs_initial_audio = track_running && !guard.tracked_audio_ready;
            let should_check = needs_initial_audio
                || ((guard.verifying() || fullscreen || track_running)
                    && checked.elapsed() >= Duration::from_secs(1));
            let check_game = (guard.verifying() || track_running) && guard.has_process_hint();
            (
                should_check,
                check_game,
                guard.process_folder().to_owned(),
                guard.exe.clone(),
                needs_initial_audio,
            )
        };
        let scanned = if should_check {
            // The state invalidates its audio snapshot whenever the game or its
            // launch hints change, including a restart during the exit grace.
            if reset {
                poll_cache.clear();
                direct.tracked.clear();
            }
            checked = Instant::now();
            let mut result = enumerate_for_poll_cached(
                check_game,
                &install_dir,
                &exe,
                baseline,
                &mut poll_cache,
                butterpollo_win_io::playnite::session_processes,
                butterpollo_win_io::process::image_path,
            );
            if check_game
                && install_dir.is_empty()
                && let Ok(poll) = &mut result
            {
                // A short-lived game launcher can exit between looks. Carry only
                // its verified process tree forward, never other games beside it.
                for (&pid, &started) in &poll.matched {
                    direct.seed(pid, started, &exe);
                }
                direct.update(&poll.processes, |_| None);
                poll.matched.clone_from(&direct.tracked);
                poll.alive = Some(!poll.matched.is_empty());
            }
            Some(result)
        } else {
            None
        };
        let mut cached_processes = None;
        let mut reconnect = false;
        let mut relaunch = false;
        let (install_dir, exe, running) = {
            let mut guard = state.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(scan) = scanned {
                let previous = guard.phase.clone();
                match scan {
                    Ok(poll) => {
                        if check_game && guard.process_folder() == install_dir && guard.exe == exe {
                            guard.tracked_audio = poll.matched;
                            guard.tracked_audio_ready = true;
                        }
                        guard.poll(checked, poll.alive);
                        guard.poll_fullscreen_at(poll.fullscreen_running, checked);
                        relaunch = guard.relaunch_menu(poll.fullscreen_running);
                        reconnect = fullscreen
                            && connector == Connector::Script
                            && poll.fullscreen_running
                            && pipe.is_none()
                            && checked >= reconnect_at;
                        cached_processes = Some(poll.processes);
                    }
                    Err(error) => {
                        tracing::warn!(id, error = %format!("{error:#}"), "Playnite game process check failed; keeping the stream open");
                        guard.poll(checked, None);
                    }
                }
                match guard.phase {
                    Phase::Exited => {
                        tracing::info!(id, "Playnite game exit confirmed; ending the stream");
                        return;
                    }
                    Phase::Untracked if previous != Phase::Untracked => tracing::warn!(
                        id,
                        "Playnite game could not be tracked; the stream stays until ended manually"
                    ),
                    _ => {}
                }
            }
            if !fullscreen && pipe.is_none() && guard.phase == Phase::Untracked {
                return;
            }
            // A game that started wins over the menu it started from.
            let game = std::mem::take(&mut guard.focus_game);
            if std::mem::take(&mut guard.focus_menu) || game {
                focus = playnite::Focus::arm(settings, Instant::now()).map(|f| (!game, f));
            }
            (
                guard.process_folder().to_owned(),
                guard.exe.clone(),
                guard.phase == Phase::Running && guard.has_process_hint(),
            )
        };
        // The game's settings files wait for its processes. They are looked
        // for without the state held: the stream's thread reads it.
        if running
            && let Some(watch) = &mut watch
            && watch.due(Instant::now())
        {
            match cached_processes
                .map(Ok)
                .unwrap_or_else(butterpollo_win_io::playnite::session_processes)
            {
                Ok(processes) => {
                    let found = watch.scan(
                        Instant::now(),
                        (&install_dir, &exe),
                        &processes,
                        butterpollo_win_io::process::image_path,
                    );
                    if !found.is_empty() {
                        tracing::info!(id, processes = ?found, "Playnite game processes recorded for its settings files");
                        state.lock().unwrap().game_processes.extend(found);
                    }
                }
                Err(error) => {
                    tracing::debug!(id, error = %format!("{error:#}"), "the Playnite game's processes could not be looked for");
                    watch.failed(Instant::now());
                }
            }
        }
        if relaunch
            && let Err(error) =
                butterpollo_win_io::playnite::launch(program, &["--startfullscreen"], environment)
        {
            tracing::error!(error = %format!("{error:#}"), "Playnite fullscreen mode could not start again; ending the stream");
            state.lock().unwrap().phase = Phase::Exited;
            return;
        }
        if let Some((menu, budget)) = &mut focus
            && budget.due(Instant::now())
        {
            let focused = bring_forward(*menu, &install_dir, &exe);
            budget.checked(Instant::now(), focused);
            // After the menu first takes focus, leave it to Playnite. A repeated focus
            // attempt can pull it over a game the player just started without the plugin.
            if (*menu && focused) || budget.finished(Instant::now()) {
                tracing::debug!(id, menu = *menu, focused, "Playnite window focus finished");
                focus = None;
            }
        }
        if reconnect {
            reconnect_at = Instant::now() + Duration::from_secs(5);
            if let Ok(connected) = Pipe::connect_cancellable(&hello, stop)
                && connected.send(&command).is_ok()
            {
                // Only restore the environment; replaying a launch could start a game twice.
                state.lock().unwrap().pipe_closed = false;
                pipe = Some(connected);
                tracing::info!("Playnite fullscreen pipe reconnected; stream environment restored");
            }
        }
    }
}
/// Bring the game's window, or Playnite's fullscreen menu, to the front;
/// true when it is in front.
fn bring_forward(menu: bool, install_dir: &str, exe: &str) -> bool {
    let Ok(processes) = butterpollo_win_io::playnite::session_processes() else {
        return false;
    };
    let candidates: Vec<u32> = processes
        .iter()
        .filter(|p| {
            if menu {
                p.name.eq_ignore_ascii_case("Playnite.FullscreenApp.exe")
            } else {
                butterpollo_win_io::process::image_path(p.pid)
                    .is_some_and(|path| playnite::game_process(&path, install_dir, exe))
            }
        })
        .map(|p| p.pid)
        .collect();
    if menu {
        return candidates
            .into_iter()
            .any(butterpollo_win_io::playnite::focus_menu);
    }
    if butterpollo_win_graphics::foreground::process().is_some_and(|p| candidates.contains(&p)) {
        return true;
    }
    candidates
        .into_iter()
        .any(butterpollo_win_io::lossless::focus)
}
pub(super) fn launch_command(id: &str, environment: &BTreeMap<String, String>) -> Value {
    if id.is_empty() {
        json!({"type":"command","command":"set-environment","env":environment})
    } else {
        json!({"type":"command","command":"launch","id":id,"env":environment})
    }
}
struct Menu {
    program: PathBuf,
    restore_desktop: bool,
}

impl Menu {
    fn close(&self, timeout: Duration) {
        let Ok(processes) = butterpollo_win_io::playnite::session_processes() else {
            return;
        };
        if self.restore_desktop {
            if butterpollo_win_io::playnite::can_restore_desktop()
                && !processes
                    .iter()
                    .any(|p| p.name.eq_ignore_ascii_case("Playnite.DesktopApp.exe"))
                && let Err(error) = butterpollo_win_io::playnite::launch(
                    &self.program,
                    &["--startdesktop"],
                    &BTreeMap::new(),
                )
            {
                tracing::warn!(%error, "could not return Playnite to Desktop mode");
            }
            return;
        }
        let fullscreen = processes
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case("Playnite.FullscreenApp.exe"))
            .filter(|p| {
                butterpollo_win_io::process::image_path(p.pid)
                    .is_some_and(|path| Path::new(&path).parent() == self.program.parent())
            })
            .map(|p| (p.pid, p.started))
            .collect();
        butterpollo_win_io::process::stop_processes(&fullscreen, timeout);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_poll_runs_with_launch_state_unlocked_and_launch_drop_stops_worker() {
        let shared = Arc::new(Mutex::new(LaunchState::default()));
        let (install_dir, exe, check_game) = {
            let mut state = shared.lock().unwrap();
            state.phase = Phase::Running;
            state.install_dir = r"C:\Games\Sample".into();
            (
                state.install_dir.clone(),
                state.exe.clone(),
                state.has_process_hint(),
            )
        };
        let poll = enumerate_for_poll(
            check_game,
            &install_dir,
            &exe,
            || {
                assert!(
                    shared.try_lock().is_ok(),
                    "session_processes must not run with LaunchState locked"
                );
                Ok(vec![
                    butterpollo_session::steam::Process {
                        pid: 42,
                        parent: 0,
                        started: 1,
                        name: "game.exe".into(),
                    },
                    butterpollo_session::steam::Process {
                        pid: 43,
                        parent: 0,
                        started: 1,
                        name: "Playnite.FullscreenApp.exe".into(),
                    },
                ])
            },
            |pid| {
                assert!(
                    shared.try_lock().is_ok(),
                    "image_path must not run with LaunchState locked"
                );
                (pid == 42).then(|| r"C:\Games\Sample\game.exe".into())
            },
        )
        .unwrap();
        assert_eq!(poll.alive, Some(true));
        assert!(poll.fullscreen_running);
        assert_eq!(poll.processes.len(), 2);

        let stop = Arc::new(AtomicBool::new(false));
        let finished = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        let finished_bg = finished.clone();
        let worker = std::thread::spawn(move || {
            while !stop_bg.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(2));
            }
            finished_bg.store(true, Ordering::Release);
        });
        let launch = Launch {
            menu: None,
            state: shared,
            stop,
            worker: Some(worker),
            baseline: Vec::new(),
            baseline_set: Arc::default(),
        };
        drop(launch);
        assert!(
            finished.load(Ordering::Acquire),
            "dropping Launch must signal stop and join its worker"
        );
    }
}
