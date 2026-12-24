//! Process discovery never runs on the packet sender: enumerating processes
//! once a second must not introduce a once-a-second audio dropout.
#[cfg(any(test, windows))]
mod windows;
use crate::state::{Session, Shared};
use anyhow::Result;
use butterpollo_config::config::Config;
use butterpollo_session::audio_scope::{Identity, tree};
#[cfg(windows)]
use butterpollo_win_io::audio::ProcessActivation;
use butterpollo_win_io::{audio::Loopback, process::AudioProcess};
#[cfg(any(windows, test))]
use std::time::Instant;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

/// The same verified process snapshot feeds capture and per-application routing.
struct Game {
    root: AudioProcess,
    family: Vec<Identity>,
}
impl Game {
    fn new(root: AudioProcess, processes: &[butterpollo_session::steam::Process]) -> Self {
        Self {
            family: tree(root.identity, processes),
            root,
        }
    }
}

#[cfg(windows)]
type Target = Result<AudioProcess, String>;
#[cfg(target_os = "linux")]
type Target = Result<Option<Loopback>, String>;

const GAME_CHANGED: &str = "this stream has no matching launched game";

pub(super) struct GameAudio {
    target: Arc<Mutex<Target>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    #[cfg(target_os = "linux")]
    revision: Option<u64>,
    #[cfg(target_os = "linux")]
    launched: Option<(Shared, String)>,
    #[cfg(windows)]
    display: bool,
    #[cfg(windows)]
    pending: Option<ProcessActivation>,
    #[cfg(windows)]
    check: Instant,
}
impl GameAudio {
    pub fn start(h: Shared, s: Arc<Session>, config: Config) -> Result<Self> {
        let display = super::config::audio_capture_mode_setting(&config) == "display";
        let restricted = s.launch.role == butterpollo_session::session::Role::InputOnly
            || butterpollo_media_policy::app_window::settings(&config).is_some();
        let generation = h
            .current_app
            .lock()
            .unwrap()
            .as_ref()
            .filter(|app| app.id == s.launch.app_id)
            .map(|app| app.generation.clone());
        #[cfg(windows)]
        let initial = Err("waiting for the launched game process".to_owned());
        #[cfg(target_os = "linux")]
        let initial = Ok(None);
        #[cfg(target_os = "linux")]
        let revision = (display && s.launch.nucleus.is_none()).then(|| s.output.revision());
        #[cfg(target_os = "linux")]
        let launched = generation
            .as_ref()
            .filter(|_| !display && s.launch.nucleus.is_none())
            .map(|generation| (h.clone(), generation.clone()));
        let target = Arc::new(Mutex::new(initial));
        let stop = Arc::new(AtomicBool::new(false));
        let worker = thread::Builder::new()
            .name("game audio target".into())
            .spawn({
                let (target, stop) = (target.clone(), stop.clone());
                move || {
                    // The game's process plays on a virtual sink while it is
                    // captured, unless the stream also plays on the PC.
                    #[cfg(windows)]
                    let mut routes = windows::Routes::default();
                    #[cfg(target_os = "linux")]
                    let mut route = None;
                    #[cfg(target_os = "linux")]
                    let mut playback = butterpollo_win_io::audio::ProcessFollower::new();
                    let stopping = || {
                        stop.load(Ordering::Acquire) || s.stopping() || h.stop.load(Ordering::Acquire)
                    };
                    while !stopping() {
                        #[cfg(target_os = "linux")]
                        let at = revision.map(|_| s.output.revision());
                        // A co-op player hears its own slot's game instance.
                        let selected = match s.launch.nucleus {
                            Some(seat) => crate::nucleus::audio(&h, seat).and_then(|root| {
                                Ok(Game::new(root, &crate::process::session_processes()?))
                            }),
                            None if display && restricted => Err(anyhow::anyhow!(
                                "Display app requires a whole display stream"
                            )),
                            None if display => display_process(&s),
                            None => launched_game(
                                &h,
                                s.launch.app_id,
                                generation.as_ref(),
                                crate::process::session_processes,
                            ),
                        }
                        .map_err(|error| format!("{error:#}"));
                        if stopping() {
                            break;
                        }
                        // Display app never reroutes arbitrary foreground programs or
                        // changes another stream's playback device.
                        if !display && !super::plays_host_audio(&config, &s.launch) {
                            #[cfg(windows)]
                            routes.update(&h, &s, &config, selected.as_ref().map_or(&[], |game| &game.family));
                            #[cfg(target_os = "linux")]
                            match butterpollo_win_io::audio_app_route::AppRoute::follow(
                                &mut route,
                                &config,
                                &h.directory,
                                selected.as_ref().ok().map(|game| &game.root),
                            ) {
                                Ok(()) => s.launch.warnings.clear("audio_game_host"),
                                Err(error) => s.launch.warnings.set("audio_game_host",
                                    format!("Game sound may also play on the PC. PipeWire could not redirect it ({error:#}).")),
                            }
                        }
                        #[cfg(windows)]
                        {
                            *target.lock().unwrap() = selected.map(|game| game.root);
                        }
                        #[cfg(target_os = "linux")]
                        {
                            // PipeWire discovery and linking can block. Hand the sender only a
                            // finished capture or a request for silence, never work to poll.
                            let mut next = selected.and_then(|game| {
                                let (session, host, stop) = (s.clone(), h.clone(), stop.clone());
                                playback.follow(
                                    game.root,
                                    &game.family,
                                    s.config.audio_channels as usize,
                                    output_rate(&s),
                                    move || stop.load(Ordering::Acquire)
                                        || session.stopping()
                                        || host.stop.load(Ordering::Acquire)
                                        || at.is_some_and(|v| session.output.revision() != v),
                                ).map_err(|error| format!("{error:#}"))
                            });
                            if stopping() {
                                break;
                            }
                            if next.is_ok() && !display && s.launch.nucleus.is_none()
                                && !h.current_app.lock().unwrap().as_ref().is_some_and(|app| {
                                    same_launch(app, s.launch.app_id, generation.as_ref())
                                })
                            {
                                route = None;
                                next = Err(GAME_CHANGED.into());
                            }
                            if next.is_err() {
                                playback.clear();
                            }
                            if !matches!(next, Ok(None)) {
                                let mut pending = target.lock().unwrap();
                                if stopping() {
                                    break;
                                }
                                if at.is_some_and(|v| s.output.revision() != v) {
                                    drop(pending);
                                    playback.clear();
                                    continue;
                                }
                                let stale = std::mem::replace(&mut *pending, next);
                                drop(pending);
                                drop(stale);
                            }
                        }
                        let interval = if display { Duration::from_millis(250) } else { Duration::from_secs(1) };
                        #[cfg(windows)]
                        thread::park_timeout(interval);
                        #[cfg(target_os = "linux")]
                        playback.wait(interval);
                    }
                }
            })?;
        Ok(Self {
            target,
            stop,
            worker: Some(worker),
            #[cfg(target_os = "linux")]
            revision,
            #[cfg(target_os = "linux")]
            launched,
            #[cfg(windows)]
            display,
            #[cfg(windows)]
            pending: None,
            #[cfg(windows)]
            check: Instant::now(),
        })
    }
    #[cfg(windows)]
    fn failed(&mut self, s: &Session, message: &str) {
        if self.display {
            s.launch.warnings.set("audio_game_only", format!("Display app is sending silence ({message}). Use a separate app on each display. Process capture requires Windows build 20348 or newer."));
        } else {
            s.launch.warnings.set("audio_game_only", format!("Game-only audio is unavailable ({message}); sending silence. No other application audio is captured. Check the game's launch entry and the Windows Audio service. Process capture requires Windows build 20348 or newer."));
        }
        self.pending = None;
        self.check = Instant::now() + Duration::from_secs(5);
    }
    #[cfg(target_os = "linux")]
    pub fn update(
        &mut self,
        s: &Session,
        capture: &mut Option<Loopback>,
        retire: &mut dyn FnMut(Loopback),
    ) {
        // Do this even if discovery is blocked in PipeWire or publishing a handoff.
        // The same display name after a round trip still has a new revision.
        if let Some(revision) = &mut self.revision {
            let now = s.output.revision();
            if now != *revision {
                *revision = now;
                if let Some(old) = capture.take() {
                    retire(old);
                }
                if let Some(worker) = &self.worker {
                    worker.thread().unpark();
                }
            }
        }
        let next = {
            let Ok(mut slot) = self.target.try_lock() else {
                return;
            };
            if matches!(*slot, Ok(None)) {
                return;
            }
            // Only a new handoff needs to check the app lock. Never wait for a launch.
            if matches!(*slot, Ok(Some(_)))
                && let Some((host, generation)) = &self.launched
            {
                let Some(app) = host.try_current_app() else {
                    return;
                };
                if !app
                    .as_ref()
                    .is_some_and(|app| same_launch(app, s.launch.app_id, Some(generation)))
                {
                    *slot = Err(GAME_CHANGED.into());
                }
            }
            std::mem::replace(&mut *slot, Ok(None))
        };
        match next {
            Ok(Some(mut ready)) if ready.current() => {
                if let Some(mut old) = capture.take()
                    && !ready.continue_from(&mut old)
                {
                    retire(old);
                }
                *capture = Some(ready);
                s.launch.warnings.clear("audio_game_only");
                s.launch.warnings.clear("audio_capture");
            }
            unavailable => {
                if let Some(old) = capture.take() {
                    retire(old);
                }
                if let Err(error) = unavailable {
                    s.launch.warnings.set("audio_game_only", format!(
                        "Waiting for application audio ({error}). Other programs stay out of the stream."
                    ));
                }
            }
        }
    }

    /// `retire` takes a capture this drops, to count what it lost.
    #[cfg(windows)]
    pub fn update(
        &mut self,
        s: &Session,
        capture: &mut Option<Loopback>,
        retire: &mut dyn FnMut(Loopback),
    ) {
        let interval = if self.display {
            Duration::from_millis(50)
        } else {
            Duration::from_secs(1)
        };
        if Instant::now() >= self.check {
            self.check = Instant::now() + interval;
            let selected = self.target.lock().unwrap().clone();
            match selected {
                Ok(target) => {
                    if capture.as_ref().and_then(Loopback::process_identity)
                        != Some(target.identity)
                        && self.pending.as_ref().map(ProcessActivation::identity)
                            != Some(target.identity)
                    {
                        if let Some(old) = capture.take() {
                            retire(old);
                        }
                        match ProcessActivation::new(target) {
                            Ok(pending) => self.pending = Some(pending),
                            Err(error) => self.failed(s, &format!("{error:#}")),
                        }
                    }
                }
                Err(error) => {
                    if let Some(old) = capture.take() {
                        retire(old);
                    }
                    self.failed(s, &error);
                    // A newly started game should become audible promptly.
                    // Only native activation failures need the longer backoff.
                    self.check = Instant::now() + interval;
                }
            }
        }
        if let Some(pending) = &self.pending {
            match pending.poll_rate(s.config.audio_channels as usize, output_rate(s)) {
                Ok(Some(value)) => {
                    *capture = Some(value);
                    self.pending = None;
                    s.launch.warnings.clear("audio_game_only");
                    s.launch.warnings.clear("audio_capture");
                    if s.config.audio_channels > 2 {
                        s.launch.warnings.set("audio_surround", "Application audio currently captures stereo and maps it into the negotiated surround layout. Choose stereo for this mode.");
                    }
                }
                Ok(None) => {}
                Err(error) => self.failed(s, &format!("{error:#}")),
            }
        }
    }
}
fn output_rate(s: &Session) -> u32 {
    if s.config.audio_codec == rubylight_protocol::audio_ext::CODEC_PCM {
        s.config
            .audio_pcm_format()
            .map_or(48_000, |fmt| fmt.rate_hz)
    } else {
        48_000
    }
}

/// Enumerate processes first so a window whose PID has just been reused
/// cannot select the new process. AudioProcess::open checks creation time
/// and session again, then keeps a handle until capture ends.
fn display_process(s: &Session) -> Result<Game> {
    let revision = s.output.revision();
    let output = s.output.read().unwrap().clone();
    let processes = butterpollo_win_io::process::processes()?;
    let windows = butterpollo_win_io::window_list::audio_windows()?;
    let id = butterpollo_session::audio_scope::display_app(&output, &windows, &processes)?;
    anyhow::ensure!(
        id.pid != std::process::id() && routable(id.pid),
        "the front window belongs to the system or the host"
    );
    let target = AudioProcess::open(id)?;
    anyhow::ensure!(
        s.output.revision() == revision,
        "the streamed display changed"
    );
    Ok(Game::new(target, &processes))
}

fn same_launch(app: &crate::process::RunningApp, id: u32, generation: Option<&String>) -> bool {
    app.id == id && Some(&app.generation) == generation
}

/// The audio process of the game launched as `app_id` in `generation`, among
/// the processes `list` gives. They are listed only while that game runs,
/// and outside `current_app`'s lock: that takes milliseconds once a second,
/// and console and launch requests wait on the lock. The generation tells a
/// replacement started in between.
fn launched_game(
    h: &Shared,
    app_id: u32,
    generation: Option<&String>,
    list: impl FnOnce() -> Result<Vec<butterpollo_session::steam::Process>>,
) -> Result<Game> {
    let launched = |app: &&crate::process::RunningApp| same_launch(app, app_id, generation);
    let missing = || anyhow::anyhow!(GAME_CHANGED);
    if h.current_app
        .lock()
        .unwrap()
        .as_ref()
        .filter(launched)
        .is_none()
    {
        return Err(missing());
    }
    let processes = list()?;
    let root = h
        .current_app
        .lock()
        .unwrap()
        .as_ref()
        .filter(launched)
        .ok_or_else(missing)
        .and_then(|app| app.audio_root(&processes))?;
    Ok(Game::new(AudioProcess::open(root)?, &processes))
}
/// A program in the Windows folder.
#[cfg(any(windows, test))]
fn windows_program(path: &str) -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let root = format!("{}\\", root.trim_end_matches('\\')).to_lowercase();
    path.to_lowercase().starts_with(&root)
}
/// Whether process `pid` may be moved: Windows' own programs a game starts
/// (conhost, WerFault) share one setting with every other process of that
/// program.
pub(super) fn routable(pid: u32) -> bool {
    #[cfg(windows)]
    {
        !butterpollo_win_io::process::image_path(pid).is_some_and(|path| windows_program(&path))
    }
    #[cfg(target_os = "linux")]
    {
        pid != 0 && pid != std::process::id()
    }
}
/// Whether a stream of `config` moves its game's sound off the PC: game-only
/// audio it streams, and doesn't also play on the PC.
pub(super) fn moves_game_sound(config: &Config, host_audio: bool) -> bool {
    super::config::audio_capture_mode_is_game(config)
        && super::config::audio_stream_enabled(config)
        && !host_audio
}
impl Drop for GameAudio {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            super::finish_worker(worker, "game audio target");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::test_support::Fixture;
    use butterpollo_session::session::Role;

    #[test]
    fn only_game_only_audio_off_the_pc_moves_the_game() {
        let game = Config::parse("audio_capture_mode = game\n").unwrap();
        assert!(moves_game_sound(&game, false));
        assert!(!moves_game_sound(&game, true));
        assert!(!moves_game_sound(&Config::default(), false));
        let muted = Config::parse("audio_capture_mode = game\nstream_audio = false\n").unwrap();
        assert!(!moves_game_sound(&muted, false));
    }

    #[test]
    fn windows_programs_a_game_starts_are_never_routed() {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        assert!(windows_program(&format!(r"{root}\System32\conhost.exe")));
        assert!(windows_program(&format!(
            r"{}\SYSTEM32\WerFault.exe",
            root.to_uppercase()
        )));
        assert!(!windows_program(
            r"E:\Games\LEGO Batman\LEGOBatmanLotDK-Win64-Shipping.exe"
        ));
        assert!(!windows_program(&format!(r"{root}Apps\game.exe")));
    }

    /// Listing the PC's processes takes milliseconds once a second; console
    /// and launch requests must not wait for it on `current_app`.
    #[test]
    fn the_game_s_processes_are_listed_outside_the_running_app_lock() {
        let fixture = Fixture::new();
        let app = fixture.host.apps.read().unwrap()[0].clone();
        let running =
            crate::process::RunningApp::with_environment(&app, Default::default()).unwrap();
        let (id, generation) = (running.id, running.generation.clone());
        *fixture.host.current_app.lock().unwrap() = Some(running);
        let mut unlocked = None;
        let _ = launched_game(&fixture.host, id, Some(&generation), || {
            unlocked = Some(fixture.host.current_app.try_lock().is_ok());
            Ok(Vec::new())
        });
        assert_eq!(
            unlocked,
            Some(true),
            "the processes were listed while current_app was locked"
        );
        // Nothing to list for once the game ended or another took its place.
        let mut listed = false;
        let error = launched_game(&fixture.host, id, Some(&"replaced".to_owned()), || {
            listed = true;
            anyhow::bail!("listing failed")
        })
        .err()
        .unwrap();
        assert!(!listed, "the processes were listed for no matching game");
        assert_eq!(
            format!("{error:#}"),
            "this stream has no matching launched game"
        );
    }

    #[test]
    fn discovery_does_not_follow_a_replacement_with_the_same_app_id() {
        let fixture = Fixture::new();
        let app = fixture.host.apps.read().unwrap()[0].clone();
        *fixture.host.current_app.lock().unwrap() =
            Some(crate::process::RunningApp::with_environment(&app, Default::default()).unwrap());
        let session = fixture.session(fixture.client(u32::MAX), Role::Stream);
        let audio = GameAudio::start(fixture.host.clone(), session, Config::default()).unwrap();
        let wait_for = |message: &str| {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                if audio
                    .target
                    .lock()
                    .unwrap()
                    .as_ref()
                    .err()
                    .is_some_and(|error| error.contains(message))
                {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "audio discovery did not report {message}"
                );
                audio.worker.as_ref().unwrap().thread().unpark();
                thread::sleep(Duration::from_millis(5));
            }
        };
        wait_for("no owned game process");
        *fixture.host.current_app.lock().unwrap() =
            Some(crate::process::RunningApp::with_environment(&app, Default::default()).unwrap());
        wait_for("no matching launched game");
        drop(audio);
    }
}
