//! Apply the shared frame pacing policy to Vulkan games. A game reads its period from a
//! fixed-size file mapped by the Rubylight layer. Keep the same inode across streams.
use anyhow::{Context, Result};
use butterpollo_config::config::Config;
use butterpollo_media_policy::framegen::{
    Policy, Rate, cap_suits_display, driver_cap::Held, queue_clamp_step,
};
use serde_json::{Value as Json, json};
use std::{
    fs::{File, OpenOptions},
    os::unix::fs::{FileExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

#[path = "../../limiter/src/file.rs"]
mod shared;

const FILE: &str = "frame-limit";
const LAYER: &str = "vulkan/implicit_layer.d/VkLayer_rubylight_limiter.json";
const MISSING: &str = "The frame limiter's Vulkan layer is not installed. Reinstall Rubylight, or limit the game itself.";

/// Open once per stream. Never truncate the backing file or replace unrelated profile data.
fn open(path: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    match options.create_new(true).open(path) {
        Ok(file) => {
            file.write_all_at(&shared::contents(0), 0)?;
            Ok(file)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let file = options.create_new(false).open(path)?;
            anyhow::ensure!(
                shared::valid(&file)?,
                "invalid frame limit file {}",
                path.display()
            );
            Ok(file)
        }
        Err(error) => Err(error.into()),
    }
}

/// A single aligned period write. The layer reads this with one atomic load per present.
fn write(file: &File, rate: Option<Rate>) -> Result<()> {
    file.write_all_at(&shared::contents(rate.map_or(0, |rate| rate.0))[8..], 8)?;
    Ok(())
}

/// Whether the Vulkan loader finds the layer: in one of the folders it looks in.
fn installed() -> bool {
    let var = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let home = var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".local/share")));
    let system = var("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    home.into_iter()
        .chain(std::env::split_paths(&system))
        .any(|folder| folder.join(LAYER).is_file())
}

struct State {
    leases: usize,
    cap: Option<Cap>,
}
static STATE: Mutex<State> = Mutex::new(State {
    leases: 0,
    cap: None,
});
fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Cap {
    path: PathBuf,
    file: File,
    nominal: Option<Rate>,
    follows_display: bool,
    queue_clamp: bool,
    /// None while a slow display suspends the cap. A lower rate drains a full render queue.
    rate: Option<Rate>,
    /// A small phase correction, never used to compute the next cap.
    steered: Option<Rate>,
}
impl Cap {
    fn new(path: PathBuf, config: &Config, policy: &Policy) -> Result<Self> {
        let file = open(&path)?;
        let mut cap = Self {
            path,
            file,
            nominal: None,
            follows_display: false,
            queue_clamp: false,
            rate: None,
            steered: None,
        };
        cap.configure(config, policy)?;
        Ok(cap)
    }
    fn configure(&mut self, config: &Config, policy: &Policy) -> Result<()> {
        let nominal = policy.enabled.then_some(policy.rate);
        self.set(nominal)?;
        self.nominal = nominal;
        self.follows_display = policy.enabled && policy.follows_display;
        self.queue_clamp = policy.enabled && config.boolean("frame_limiter_queue_clamp", false);
        Ok(())
    }
    fn set(&mut self, rate: Option<Rate>) -> Result<()> {
        write(&self.file, rate)?;
        self.steered = None;
        if self.rate != rate {
            tracing::info!(limit_mhz = rate.map_or(0, |rate| rate.0), file = %self.path.display(), "game frame limit");
        }
        self.rate = rate;
        Ok(())
    }
    fn adjust(&mut self, rate: Option<Rate>) {
        if let Err(error) = self.set(rate) {
            tracing::warn!(%error, "the game frame limit could not be changed");
        }
    }
}

impl State {
    fn single(&mut self) -> Option<&mut Cap> {
        self.cap.as_mut().filter(|_| self.leases == 1)
    }
}

pub fn take_stale_nvidia(_directory: &Path) -> Option<String> {
    None
}
/// Takes off a cap that a host which ended without doing so left behind.
pub fn recover(directory: &Path) -> Result<()> {
    let file = directory.join(FILE);
    if file.exists() {
        write(&open(&file)?, None)?;
    }
    Ok(())
}
/// Lets games find this host's file which it does not start itself: those of a Steam that runs
/// already. The host that started last has them.
pub fn publish(directory: &Path) -> Result<()> {
    let link = shared::link().context("no home folder")?;
    publish_at(directory, &link)
}
fn publish_at(directory: &Path, link: &Path) -> Result<()> {
    let file = std::path::absolute(directory.join(FILE))?;
    write(&open(&file)?, None)?;
    if file == link {
        return Ok(());
    }
    match std::fs::read_link(link) {
        Ok(now) if now == file => return Ok(()),
        Ok(old) => anyhow::ensure!(old.ends_with(FILE), "unexpected link {}", link.display()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
        Err(error) => return Err(error.into()),
    }
    let folder = link.parent().context("no folder for the link")?;
    std::fs::create_dir_all(folder)?;
    // Replaced in one step: a game may look for it at any time.
    let stage = tempfile::tempdir_in(folder)?;
    let new = stage.path().join(FILE);
    std::os::unix::fs::symlink(&file, &new)?;
    std::fs::rename(&new, link).with_context(|| format!("could not write {}", link.display()))
}
/// Whether the configured limiter can apply a cap now.
pub fn provider_usable(_config: &Config) -> bool {
    installed()
}
pub fn warn_automatic_cap_needs_rtss_once(_config: &Config) {}
/// No graphics driver on Linux limits games for the host.
pub fn driver_usable() -> bool {
    false
}
pub fn settle_driver(_limit: std::time::Duration) {}
/// What holds the games of a stream with `policy`, for the console.
pub fn held(policy: &Policy) -> Held {
    match &state().cap {
        Some(cap) if cap.nominal.is_some() => cap
            .rate
            .map_or_else(|| Held::none("display"), |rate| Held::by("layer", rate, "")),
        _ if policy.enabled || policy.uncapped => Held::none("not_available"),
        _ => Held::none(""),
    }
}
/// Only a cap the user asked for is missed.
pub fn current_warning(policy: &Policy, explicit: bool) -> Option<String> {
    (explicit && policy.enabled && !installed()).then(|| MISSING.to_owned())
}
/// Holds the cap; the last one to go takes it off.
pub struct Lease;
impl Lease {
    pub fn warning(&self, policy: &Policy, explicit: bool) -> Option<String> {
        current_warning(policy, explicit)
    }
    pub fn acquire(directory: &Path, config: &Config, policy: &Policy) -> Result<Self> {
        let mut state = state();
        state.leases += 1;
        if state.leases == 1 && provider_usable(config) {
            match Cap::new(directory.join(FILE), config, policy) {
                Ok(cap) => state.cap = Some(cap),
                Err(error) => tracing::warn!(%error, "the frame limit could not be set"),
            }
        } else if state.leases == 2
            && let Some(cap) = &mut state.cap
        {
            // Neither stream gets to steer a shared game.
            cap.adjust(cap.nominal);
        }
        Ok(Self)
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        let mut state = state();
        state.leases = state.leases.saturating_sub(1);
        if state.leases == 0
            && let Some(mut cap) = state.cap.take()
        {
            cap.adjust(None);
        }
    }
}
/// The cap is shared by the process' Vulkan games. A second stream cannot change it.
pub fn can_retarget() -> bool {
    let state = state();
    state.leases == 1 && state.cap.is_some()
}
/// Moves a running cap to the policy's rate.
pub fn retarget_rate(config: &Config, policy: &Policy, on_done: impl FnOnce() + Send + 'static) {
    {
        let mut state = state();
        if let Some(cap) = state.single()
            && let Err(error) = cap.configure(config, policy)
        {
            tracing::warn!(error = %format!("{error:#}"), "the frame limit could not be changed");
        }
    }
    on_done();
}
/// Moves a running cap by a hair, to shift when the game's pictures come. The policy's rate stays
/// the one reported and returned to.
pub fn steer(rate: Rate) {
    let mut state = state();
    let Some(cap) = state.single() else { return };
    if cap.rate.is_none() || cap.rate != cap.nominal || cap.steered.or(cap.rate) == Some(rate) {
        return;
    }
    match write(&cap.file, Some(rate)) {
        Ok(()) => cap.steered = Some(rate),
        Err(error) => tracing::warn!(%error, "the game frame limit could not be steered"),
    }
}
pub fn active_rate() -> Option<Rate> {
    state().cap.as_ref()?.rate
}
/// What a game is started with to take the cap. Nothing where the app sets this itself.
pub fn game_environment<'a>(
    mut own: impl Iterator<Item = &'a String>,
) -> Vec<(&'static str, String)> {
    let state = state();
    match &state.cap {
        Some(cap)
            if cap.nominal.is_some() && !own.any(|key| key.starts_with("RUBYLIGHT_LIMITER")) =>
        {
            vec![
                ("RUBYLIGHT_LIMITER", "1".to_owned()),
                (
                    "RUBYLIGHT_LIMITER_FILE",
                    cap.path.to_string_lossy().into_owned(),
                ),
            ]
        }
        _ => Vec::new(),
    }
}
pub fn status(config: &Config) -> Json {
    let on = butterpollo_media_policy::framegen::limiter_mode(config)
        != butterpollo_media_policy::framegen::LimiterMode::Off;
    let installed = provider_usable(config);
    json!({"status":true,"enabled":on,"configured_provider":if on {"auto"} else {"none"},
        "active_provider":"none","rtss_available":false,"configured_path":"","path_configured":false,
        "resolved_path":"","path_exists":false,"hooks_found":false,"rtss_version":null,
        "profile_found":false,"can_bootstrap_profile":false,"process_running":false,
        "message":if installed {"Rubylight limits Vulkan games while a device streams."} else {MISSING}})
}
pub fn follow_display(display: Option<Rate>) {
    let mut state = state();
    let Some(cap) = state.single().filter(|cap| cap.follows_display) else {
        return;
    };
    if let (Some(nominal), Some(display)) = (cap.nominal, display) {
        let running = cap_suits_display(nominal, display);
        if running != cap.rate.is_some() {
            cap.adjust(running.then_some(nominal));
        }
    }
}
pub fn following() -> bool {
    state().single().is_some_and(|cap| cap.follows_display)
}
pub fn queue_clamping() -> bool {
    state()
        .single()
        .is_some_and(|cap| cap.queue_clamp && cap.rate.is_some())
}
pub fn pending_sign_in() -> bool {
    false
}
pub fn display_read_due(window_due: bool, following: bool) -> bool {
    window_due || following
}
pub fn follow_queue_clamp(rendered_fps_milli: u32, gpu_busy_percent: Option<u8>, _card_full: bool) {
    let mut state = state();
    let Some(cap) = state.single().filter(|cap| cap.queue_clamp) else {
        return;
    };
    let (Some(nominal), Some(rate)) = (cap.nominal, cap.rate) else {
        return;
    };
    let current = (rate != nominal).then_some(rate);
    let next = queue_clamp_step(nominal, current, rendered_fps_milli, gpu_busy_percent);
    if current != next {
        cap.adjust(next.or(Some(nominal)));
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInApply {
    Idle,
    Finished,
}
pub fn try_apply_pending_sign_in() -> SignInApply {
    SignInApply::Idle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_find_the_file_of_the_host_that_started_last() {
        let folder = tempfile::tempdir().unwrap();
        let link = folder.path().join("state/rubylight/frame-limit");
        for host in ["first", "second", "second"] {
            let directory = folder.path().join(host);
            std::fs::create_dir_all(&directory).unwrap();
            publish_at(&directory, &link).unwrap();
            write(&open(&directory.join(FILE)).unwrap(), Some(Rate(119_730))).unwrap();
            assert_eq!(std::fs::read(&link).unwrap(), shared::contents(119_730));
        }
        // Nothing but the link is left in its folder.
        assert_eq!(
            std::fs::read_dir(link.parent().unwrap()).unwrap().count(),
            1
        );
    }

    #[test]
    fn unrelated_profile_and_state_files_are_untouched() {
        let folder = tempfile::tempdir().unwrap();
        let other = folder.path().join("unrelated");
        std::fs::write(&other, b"private contents").unwrap();
        assert!(open(&other).is_err());
        assert!(publish_at(folder.path(), &other).is_err());
        assert_eq!(std::fs::read(other).unwrap(), b"private contents");
    }

    /// The cap is shared by the process.
    #[test]
    fn the_cap_follows_the_stream_and_ends_with_it() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(FILE);
        let config = Config::parse("frame_limiter_queue_clamp = true").unwrap();
        let mut policy = Policy::resolve(&config, Rate(119_730), true, "none", false).unwrap();
        *state() = State {
            leases: 1,
            cap: Some(Cap::new(file.clone(), &config, &policy).unwrap()),
        };
        let lease = Lease;
        retarget_rate(&config, &policy, || {});
        let holds = |millihertz| {
            assert_eq!(
                std::fs::read(&file).unwrap(),
                shared::contents(millihertz),
                "{millihertz}"
            );
        };
        holds(119_730);
        assert_eq!(active_rate(), Some(Rate(119_730)));
        assert_eq!(game_environment(std::iter::empty()).len(), 2);
        // Steered, and back at the policy's rate with the next change.
        steer(Rate(119_733));
        holds(119_733);
        assert_eq!(active_rate(), Some(Rate(119_730)));
        let own = "RUBYLIGHT_LIMITER_FILE".to_owned();
        assert!(game_environment(std::iter::once(&own)).is_empty());
        assert!(following());
        follow_display(Some(Rate(120_000)));
        holds(0);
        assert!(!queue_clamping());
        follow_display(Some(Rate(240_000)));
        holds(119_730);
        follow_queue_clamp(119_730, Some(99), true);
        holds(119_730);
        follow_queue_clamp(90_000, Some(99), false);
        steer(Rate(119_733));
        follow_queue_clamp(87_300, Some(95), false);
        holds(87_300);
        let other = Lease::acquire(folder.path(), &config, &policy).unwrap();
        holds(119_730);
        assert!(!queue_clamping() && !following());
        drop(other);
        policy.rate = Rate(59_865);
        retarget_rate(&config, &policy, || {});
        holds(59_865);
        drop(lease);
        holds(0);
        assert_eq!(active_rate(), None);
        assert!(game_environment(std::iter::empty()).is_empty());
    }
}
