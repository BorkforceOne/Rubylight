//! Host runtime coordinator for physical monitor privacy curtains.
//!
//! Bridges the pure state machine (`butterpollo_session::privacy_curtain::CurtainState`),
//! poster image decoding (`butterpollo_win_graphics::image::decode_bgra`), and
//! platform curtain windows (`butterpollo_win_display::privacy_curtain`).
//!
//! Lock discipline: never drop [`CurtainHandle`] while holding the internal mutex, because
//! `CurtainHandle::drop` joins the curtain thread whose emergency-dismiss callback also
//! locks the mutex.

use butterpollo_config::config::{Config, PrivacyCurtainMode};
use butterpollo_session::privacy_curtain::{
    Coverage, CoverageAction, CoverageWatch, CurtainState, DesiredCurtain, Journal,
    MAX_IMAGE_DIMENSION, validate_image_file,
};
use butterpollo_win_display::privacy_curtain::{CurtainHandle, CurtainSpec, PosterBitmap};
use serde::Serialize;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

/// Live snapshot reported to the Web Console and Native API.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CurtainSnapshot {
    pub mode: PrivacyCurtainMode,
    pub active: bool,
    pub emergency_dismissed: bool,
    pub can_toggle: bool,
    pub monitors_covered: u32,
    pub monitors_total: u32,
    pub coverage_complete: bool,
}

type Key = (PrivacyCurtainMode, Option<String>, Option<String>);

trait Backend: Send + Sync {
    fn raise(
        &self,
        desired: &DesiredCurtain,
        on_emergency: Arc<dyn Fn() + Send + Sync>,
        _cancelled: &dyn Fn() -> bool,
    ) -> anyhow::Result<ActiveCurtain>;
}

enum ActiveCurtain {
    Platform {
        handle: CurtainHandle,
        #[cfg(target_os = "linux")]
        _hotkey: Option<butterpollo_win_io::hotkey::Hotkey>,
    },
    #[cfg(test)]
    Fake(FakeCurtain),
}

#[cfg(test)]
struct FakeCurtain {
    monitors: u32,
    total: u32,
    on_drop: Option<Box<dyn FnOnce() + Send>>,
}

#[cfg(test)]
impl Drop for FakeCurtain {
    fn drop(&mut self) {
        if let Some(cb) = self.on_drop.take() {
            cb();
        }
    }
}

impl ActiveCurtain {
    fn coverage(&self) -> Coverage {
        match self {
            Self::Platform { handle, .. } => handle.coverage(),
            #[cfg(test)]
            Self::Fake(f) => Coverage {
                covered: f.monitors,
                total: f.total,
            },
        }
    }
}

struct PlatformBackend;

impl Backend for PlatformBackend {
    fn raise(
        &self,
        desired: &DesiredCurtain,
        on_emergency: Arc<dyn Fn() + Send + Sync>,
        _cancelled: &dyn Fn() -> bool,
    ) -> anyhow::Result<ActiveCurtain> {
        let poster = if desired.mode == PrivacyCurtainMode::Poster {
            load_poster(desired.image_path.as_deref())
        } else {
            None
        };
        let spec = CurtainSpec {
            mode: desired.mode,
            captured_output: desired.captured_output.clone(),
            poster,
        };
        anyhow::ensure!(!_cancelled(), "privacy curtain cancelled");
        #[cfg(target_os = "macos")]
        let handle = CurtainHandle::show(spec, move || on_emergency())?;
        #[cfg(not(target_os = "macos"))]
        let handle = CurtainHandle::show_until(spec, move || on_emergency(), _cancelled)?;
        #[cfg(target_os = "linux")]
        let hotkey = handle.dismiss_signal().and_then(|dismiss| {
            butterpollo_win_io::hotkey::Hotkey::register(0x1b, 3, dismiss)
                .inspect_err(|error| tracing::warn!(%error, "Ctrl+Alt+Esc unavailable. Dismiss the privacy curtain from the console"))
                .ok()
        });
        Ok(ActiveCurtain::Platform {
            handle,
            #[cfg(target_os = "linux")]
            _hotkey: hotkey,
        })
    }
}

fn load_poster(raw: Option<&str>) -> Option<PosterBitmap> {
    let raw = raw?;
    let path = match validate_image_file(raw) {
        Ok(Some(path)) => path,
        Ok(None) => return None,
        Err(error) => {
            tracing::warn!(%error, "privacy poster image rejected; falling back to built-in dark poster");
            return None;
        }
    };
    match butterpollo_win_graphics::image::decode_bgra(&path, MAX_IMAGE_DIMENSION) {
        Ok((width, height, bgra)) => Some(PosterBitmap {
            width,
            height,
            bgra,
        }),
        Err(error) => {
            tracing::warn!(
                %error,
                path = %path.display(),
                "privacy poster image could not be decoded; falling back to built-in dark poster"
            );
            None
        }
    }
}

struct Lease {
    session: std::sync::Weak<crate::state::Session>,
    required: bool,
    watch: CoverageWatch,
    warning: bool,
    hide_at: Option<Instant>,
}

struct Inner {
    leases: HashMap<String, Lease>,
    retry_at: Option<Instant>,
    state: CurtainState,
    active_key: Option<Key>,
    handle: Option<ActiveCurtain>,
    /// Monotonic generation bumped on every handle replacement or emergency dismiss so a
    /// stale curtain thread callback can never clear a newer curtain's active state.
    generation: u64,
}

/// Serialize writes and clears, sampling the newest published state only
/// after taking our turn. The session tick never waits for the filesystem.
fn persist(inner: &Mutex<Inner>, serial: &Mutex<()>, profile_dir: &Path) {
    let _writing = serial.lock().unwrap_or_else(PoisonError::into_inner);
    let entry = {
        let inner = inner.lock().unwrap_or_else(PoisonError::into_inner);
        inner
            .active_key
            .as_ref()
            .map(|key| (key.0, inner.state.active_session_count()))
    };
    if let Some((mode, active_sessions)) = entry {
        let updated_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let _ = Journal {
            mode,
            active_sessions,
            updated_at_ms,
        }
        .write(profile_dir);
    } else {
        let _ = Journal::clear(profile_dir);
    }
}

/// Host-owned coordinator for physical monitor privacy curtains across concurrent streams.
pub struct PrivacyCurtain {
    inner: Arc<Mutex<Inner>>,
    /// Serializes `apply_desired` so at most one curtain thread (and its global
    /// `Ctrl+Alt+Esc` emergency hotkey) ever exists at a time. Never acquired by
    /// `emergency_dismiss`, `on_emergency`, or `snapshot`.
    apply_lock: Arc<Mutex<()>>,
    journal_lock: Arc<Mutex<()>>,
    backend: Arc<dyn Backend>,
}

impl Default for PrivacyCurtain {
    fn default() -> Self {
        Self::with_backend(Arc::new(PlatformBackend))
    }
}

impl PrivacyCurtain {
    fn with_backend(backend: Arc<dyn Backend>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                leases: HashMap::new(),
                retry_at: None,
                state: CurtainState::default(),
                active_key: None,
                handle: None,
                generation: 0,
            })),
            apply_lock: Arc::new(Mutex::new(())),
            journal_lock: Arc::default(),
            backend,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Startup crash recovery: clear any stale journal left by an earlier crashed host process.
    /// Windows already destroyed the dead process's curtain HWNDs immediately upon exit.
    pub fn recover_on_startup(profile_dir: &Path) {
        if let Some(journal) = Journal::read(profile_dir) {
            tracing::info!(
                mode = ?journal.mode,
                sessions = journal.active_sessions,
                "cleared stale privacy curtain journal after previous host exit"
            );
            let _ = Journal::clear(profile_dir);
        }
    }

    /// Register a stream with the privacy curtain coordinator and return an RAII guard that
    /// removes the stream and tears down the curtain automatically when dropped.
    pub fn begin_stream(
        &self,
        session_id: String,
        config: &Config,
        captured_output: Option<String>,
        profile_dir: &Path,
    ) -> StreamCurtainGuard {
        let mode = config.privacy_curtain_mode();
        let image_path = config.get("privacy_curtain_image", "").to_owned();
        let desired = {
            let mut inner = self.lock();
            inner
                .state
                .begin_stream(session_id.clone(), mode, image_path, captured_output)
        };
        self.apply_desired(&desired, profile_dir);
        StreamCurtainGuard {
            coordinator: self.clone_handle(),
            session_id,
            profile_dir: profile_dir.to_path_buf(),
        }
    }

    /// Console or host-control request without a streaming lease.
    pub fn set_mode(&self, mode: PrivacyCurtainMode, profile_dir: &Path) -> CurtainSnapshot {
        self.set_mode_for(None, mode, profile_dir)
    }

    pub fn set_mode_for(
        &self,
        requester: Option<&str>,
        mode: PrivacyCurtainMode,
        profile_dir: &Path,
    ) -> CurtainSnapshot {
        let desired = self.lock().state.set_override(requester, mode);
        self.apply_desired(&desired, profile_dir);
        self.snapshot(true)
    }

    /// Fail-safe emergency dismiss (`Ctrl+Alt+Esc`, display restore hotkey, or console button).
    pub fn emergency_dismiss(&self, profile_dir: &Path) {
        let (was_active, old_handle) = {
            let mut inner = self.lock();
            let (was_active, _) = inner.state.emergency_dismiss();
            inner.generation = inner.generation.wrapping_add(1);
            inner.active_key = None;
            (was_active, inner.handle.take())
        };
        drop(old_handle);
        persist(&self.inner, &self.journal_lock, profile_dir);
        if was_active {
            tracing::info!("physical monitor privacy curtain dismissed");
        }
    }

    /// Current status snapshot for Web Console or Native API.
    pub fn snapshot(&self, can_toggle: bool) -> CurtainSnapshot {
        let inner = self.lock();
        let desired = inner.state.desired();
        let coverage = inner
            .handle
            .as_ref()
            .map_or_else(Coverage::default, ActiveCurtain::coverage);
        let active = desired.active && coverage.complete();
        let monitors_covered = if desired.active { coverage.covered } else { 0 };
        CurtainSnapshot {
            mode: if desired.active {
                desired.mode
            } else {
                PrivacyCurtainMode::Off
            },
            active,
            emergency_dismissed: desired.emergency_dismissed,
            can_toggle: can_toggle && inner.state.active_session_count() > 0,
            monitors_covered,
            monitors_total: coverage.total,
            coverage_complete: active,
        }
    }

    fn end_stream(&self, session_id: &str, profile_dir: &Path) {
        let desired = {
            let mut inner = self.lock();
            inner.leases.remove(session_id);
            let desired = inner.state.end_stream(session_id);
            if !desired.active {
                // Invalidate even a pre-ready worker before waiting on any
                // serialization. The apply worker retains ownership until reaped.
                inner.generation = inner.generation.wrapping_add(1);
                inner.active_key = None;
                match inner.handle.as_ref() {
                    None => return,
                    Some(ActiveCurtain::Platform { handle, .. }) => {
                        #[cfg(not(target_os = "macos"))]
                        handle.signal_stop();
                        #[cfg(target_os = "macos")]
                        if let Some(stop) = handle.dismiss_signal() {
                            stop();
                        }
                    }
                    #[cfg(test)]
                    Some(ActiveCurtain::Fake(_)) => {}
                }
            }
            desired
        };
        if desired.active {
            self.apply_desired(&desired, profile_dir);
            return;
        }
        let coordinator = self.clone_handle();
        let directory = profile_dir.to_owned();
        if let Err(error) = std::thread::Builder::new()
            .name("curtain-retire".into())
            .spawn(move || coordinator.apply_desired(&desired, &directory))
        {
            tracing::warn!(%error, "could not start curtain cleanup");
            // The stop signal was already sent. Preserve cleanup on resource exhaustion.
            let latest = self.lock().state.desired();
            self.apply_desired(&latest, profile_dir);
        }
    }

    /// Called by the host's session tick, never on a frame or control thread.
    pub(crate) fn tick(&self, h: &crate::state::Shared) {
        self.tick_at(h, Instant::now());
    }

    fn tick_at(&self, h: &crate::state::Shared, now: Instant) {
        let mut inner = self.lock();
        if inner.leases.is_empty() {
            return;
        }
        let Inner {
            state,
            leases,
            handle,
            retry_at,
            ..
        } = &mut *inner;
        let up = state.raised();
        let coverage = if up {
            handle
                .as_ref()
                .map_or_else(Coverage::default, ActiveCurtain::coverage)
        } else {
            Coverage::default()
        };
        // The Windows worker can replace a missing popup between two session ticks.
        #[cfg(windows)]
        let repaired =
            matches!(handle, Some(ActiveCurtain::Platform { handle, .. }) if handle.take_loss());
        #[cfg(not(windows))]
        let repaired = false;
        let mut changes = Vec::new();
        for (id, lease) in leases {
            let requested = state.requested(id);
            let action = lease
                .watch
                .observe(now, requested, coverage, lease.required);
            let action = if repaired && requested && coverage.complete() {
                CoverageAction::Warn
            } else {
                action
            };
            let hide = lease.hide_at.is_some_and(|at| now >= at || !requested);
            if !hide
                && (action == CoverageAction::Wait
                    || (action == CoverageAction::Clear && !lease.warning))
            {
                continue;
            }
            if let Some(session) = lease.session.upgrade().filter(|s| !s.stopping()) {
                if action == CoverageAction::Warn {
                    lease.hide_at = Some(now + Duration::from_secs(5));
                } else if hide {
                    lease.hide_at = None;
                }
                lease.warning = action != CoverageAction::Clear;
                changes.push((session, action, hide));
            }
        }
        let retry = up
            && retry_at.is_none_or(|at| now >= at)
            && (handle.is_none()
                || matches!(handle, Some(ActiveCurtain::Platform { handle, .. }) if handle.needs_retry()));
        if retry {
            *retry_at = Some(now + Duration::from_secs(1));
        }
        drop(inner);
        for (s, action, hide) in changes {
            if hide {
                s.couch_menu.warning(None);
            }
            const CODE: &str = "privacy_curtain";
            match action {
                CoverageAction::Stop => {
                    // A device may have switched off while we released the coordinator lock.
                    if self.lock().state.requested(&s.launch.id) {
                        s.fail("Privacy curtain could not cover every physical monitor for three seconds. Check the displays before reconnecting.");
                    }
                }
                CoverageAction::Warn => {
                    s.launch.warnings.set(
                        CODE,
                        "Privacy curtain incomplete. Someone at the PC may see the screen.",
                    );
                    crate::couch_menu::privacy_warning(h, &s);
                }
                CoverageAction::Clear => {
                    s.launch.warnings.clear(CODE);
                }
                CoverageAction::Wait => {}
            }
        }
        // A compositor disconnect, a topology event on Linux, or startup on a
        // secure desktop can end the window worker. Never retry a local dismissal.
        if retry && self.apply_lock.try_lock().is_ok() {
            let coordinator = self.clone_handle();
            let directory = h.directory.clone();
            let _ = std::thread::Builder::new()
                .name("curtain-retry".into())
                .spawn(move || {
                    let desired = coordinator.lock().state.desired();
                    coordinator.apply_desired(&desired, &directory);
                });
        }
    }

    fn clone_handle(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
            apply_lock: Arc::clone(&self.apply_lock),
            journal_lock: Arc::clone(&self.journal_lock),
            backend: Arc::clone(&self.backend),
        }
    }

    fn apply_desired(&self, _hint: &DesiredCurtain, profile_dir: &Path) {
        let _applying = self
            .apply_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        loop {
            let (desired, key, raise_gen, old) = {
                let mut inner = self.lock();
                let latest = inner.state.desired();
                if !latest.active {
                    inner.generation = inner.generation.wrapping_add(1);
                    inner.active_key = None;
                    let old = inner.handle.take();
                    drop(inner);
                    drop(old);
                    persist(&self.inner, &self.journal_lock, profile_dir);
                    return;
                }
                let latest_key: Key = (
                    latest.mode,
                    latest.image_path.clone(),
                    latest.captured_output.clone(),
                );
                if inner.active_key.as_ref() == Some(&latest_key)
                    && inner.handle.is_some()
                    && !matches!(&inner.handle, Some(ActiveCurtain::Platform { handle, .. }) if handle.needs_retry())
                {
                    return;
                }
                inner.generation = inner.generation.wrapping_add(1);
                let raise_gen = inner.generation;
                inner.active_key = None;
                let old = inner.handle.take();
                (latest, latest_key, raise_gen, old)
            };
            // Drop previous window handle outside `self.inner` before spawning the replacement
            // so the previous thread unregisters `Ctrl+Alt+Esc` before the new one registers it.
            drop(old);

            let inner_weak = Arc::downgrade(&self.inner);
            let dismiss_dir = profile_dir.to_path_buf();
            let journal_lock = self.journal_lock.clone();
            let on_emergency: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                if let Some(inner_arc) = inner_weak.upgrade() {
                    let mut inner = inner_arc.lock().unwrap_or_else(PoisonError::into_inner);
                    if inner.generation != raise_gen {
                        return;
                    }
                    let _ = inner.state.emergency_dismiss();
                    inner.generation = inner.generation.wrapping_add(1);
                    inner.active_key = None;
                    // Do not take/drop handle here — we are executing on the curtain thread itself.
                    drop(inner);
                    persist(&inner_arc, &journal_lock, &dismiss_dir);
                }
            });

            match self.backend.raise(&desired, on_emergency, &|| {
                self.lock().generation != raise_gen
            }) {
                Ok(handle) => {
                    let covered = handle.coverage().covered;
                    let mut installed = false;
                    let mut retry = false;
                    let (replaced, discard) = {
                        let mut inner = self.lock();
                        let latest = inner.state.desired();
                        let latest_key: Key = (
                            latest.mode,
                            latest.image_path.clone(),
                            latest.captured_output.clone(),
                        );
                        if inner.generation == raise_gen && latest.active && latest_key == key {
                            inner.active_key = Some(key);
                            let replaced = inner.handle.replace(handle);
                            installed = true;
                            (replaced, None)
                        } else {
                            // Desired state changed while raising: discard this handle and
                            // reconcile to the latest state if another active key is wanted.
                            retry = latest.active && latest_key != key;
                            (None, Some(handle))
                        }
                    };
                    drop(replaced);
                    drop(discard);
                    if !retry {
                        persist(&self.inner, &self.journal_lock, profile_dir);
                    }
                    if installed {
                        tracing::info!(
                            mode = ?desired.mode,
                            monitors_covered = covered,
                            "physical monitor privacy curtain worker started"
                        );
                    }
                    if !retry {
                        return;
                    }
                }
                Err(error) => {
                    tracing::warn!(%error, "could not raise physical monitor privacy curtain");
                    persist(&self.inner, &self.journal_lock, profile_dir);
                    return;
                }
            }
        }
    }
}

/// RAII stream lease for the physical monitor privacy curtain.
pub struct StreamCurtainGuard {
    coordinator: PrivacyCurtain,
    session_id: String,
    profile_dir: PathBuf,
}

impl StreamCurtainGuard {
    pub(crate) fn watch(self, session: &Arc<crate::state::Session>, required: bool) -> Self {
        self.coordinator.lock().leases.insert(
            self.session_id.clone(),
            Lease {
                session: Arc::downgrade(session),
                required,
                watch: CoverageWatch::default(),
                warning: false,
                hide_at: None,
            },
        );
        self
    }
}

impl Drop for StreamCurtainGuard {
    fn drop(&mut self) {
        self.coordinator
            .end_stream(&self.session_id, &self.profile_dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FakeBackend {
        raises: AtomicUsize,
        monitors: u32,
        last_emergency: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    }

    impl Backend for FakeBackend {
        fn raise(
            &self,
            _desired: &DesiredCurtain,
            on_emergency: Arc<dyn Fn() + Send + Sync>,
            _cancelled: &dyn Fn() -> bool,
        ) -> anyhow::Result<ActiveCurtain> {
            self.raises.fetch_add(1, Ordering::SeqCst);
            *self.last_emergency.lock().unwrap() = Some(on_emergency);
            Ok(ActiveCurtain::Fake(FakeCurtain {
                monitors: self.monitors,
                total: self.monitors,
                on_drop: None,
            }))
        }
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "rubylight-privacy-curtain-{tag}-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn guard_raises_curtain_writes_journal_and_tears_down_on_drop() {
        let dir = TempDir::new("guard");
        let backend = Arc::new(FakeBackend {
            raises: AtomicUsize::new(0),
            monitors: 2,
            last_emergency: Mutex::new(None),
        });
        let curtain = PrivacyCurtain::with_backend(backend.clone());
        let config = Config::parse("privacy_curtain_mode = blank\n").unwrap();

        {
            let _guard = curtain.begin_stream("s1".into(), &config, None, dir.path());
            let snap = curtain.snapshot(true);
            assert!(snap.active);
            assert_eq!(snap.mode, PrivacyCurtainMode::Blank);
            assert_eq!(snap.monitors_covered, 2);
            assert!(Journal::read(dir.path()).is_some());
        }

        // Guard dropped -> torn down and journal cleared.
        let snap = curtain.snapshot(true);
        assert!(!snap.active);
        assert_eq!(snap.mode, PrivacyCurtainMode::Off);
        assert_eq!(snap.monitors_covered, 0);
        let until = Instant::now() + Duration::from_secs(3);
        while Journal::read(dir.path()).is_some() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(Journal::read(dir.path()).is_none());
        assert_eq!(backend.raises.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn last_lease_invalidates_pending_work_without_waiting_for_setup_or_disk() {
        let dir = TempDir::new("blocked");
        let curtain = PrivacyCurtain::with_backend(Arc::new(FakeBackend {
            raises: AtomicUsize::new(0),
            monitors: 1,
            last_emergency: Mutex::new(None),
        }));
        let config = Config::parse("privacy_curtain_mode = blank\n").unwrap();
        let lease = curtain.begin_stream("s".into(), &config, None, dir.path());
        let generation = curtain.lock().generation;
        let applying = curtain.apply_lock.lock().unwrap();
        let writing = curtain.journal_lock.lock().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let ending = std::thread::spawn(move || {
            drop(lease);
            let _ = tx.send(());
        });
        let result = rx.recv_timeout(Duration::from_secs(2));
        drop(applying);
        drop(writing);
        ending.join().unwrap();
        result.expect("teardown waited for a slow apply or journal");
        assert_ne!(curtain.lock().generation, generation);
        assert!(!curtain.snapshot(true).active);

        // A late cleanup must never clear the next stream's entry.
        let _next = curtain.begin_stream("next".into(), &config, None, dir.path());
        assert!(Journal::read(dir.path()).is_some());
        assert!(curtain.snapshot(true).active);
    }

    #[test]
    fn emergency_dismiss_and_live_toggle_work_safely() {
        let dir = TempDir::new("dismiss");
        let backend = Arc::new(FakeBackend {
            raises: AtomicUsize::new(0),
            monitors: 1,
            last_emergency: Mutex::new(None),
        });
        let curtain = PrivacyCurtain::with_backend(backend.clone());
        let config = Config::parse("privacy_curtain_mode = blank\n").unwrap();
        let _guard = curtain.begin_stream("s1".into(), &config, None, dir.path());

        // Simulate local emergency callback firing from the curtain thread (handle still in slot).
        let cb = backend.last_emergency.lock().unwrap().clone().unwrap();
        cb();
        let snap = curtain.snapshot(true);
        assert!(!snap.active);
        assert!(snap.emergency_dismissed);
        assert_eq!(snap.monitors_covered, 0);
        assert!(Journal::read(dir.path()).is_none());

        let snap = curtain.set_mode(PrivacyCurtainMode::Poster, dir.path());
        assert!(snap.active);
        assert_eq!(snap.mode, PrivacyCurtainMode::Poster);
        assert_eq!(snap.monitors_covered, 1);
        assert!(!snap.emergency_dismissed);
        assert!(Journal::read(dir.path()).is_some());

        curtain.emergency_dismiss(dir.path());
        let snap = curtain.snapshot(true);
        assert!(!snap.active);
        assert!(snap.emergency_dismissed);
        assert_eq!(snap.monitors_covered, 0);
        assert!(Journal::read(dir.path()).is_none());
    }

    #[test]
    fn partial_coverage_warns_and_local_dismissal_stops_only_a_requesting_stream() {
        use crate::state::test_support::Fixture;
        use butterpollo_session::session::Role;
        let f = Fixture::new();
        let session = f.session(f.client(0), Role::Stream);
        let other = f.session(f.client(0), Role::Stream);
        let curtain = PrivacyCurtain::with_backend(Arc::new(FakeBackend {
            raises: AtomicUsize::new(0),
            monitors: 2,
            last_emergency: Mutex::new(None),
        }));
        let config = Config::parse("privacy_curtain_mode = blank\n").unwrap();
        let dir = &f.host.directory;
        let _on = curtain
            .begin_stream(session.launch.id.clone(), &config, None, dir)
            .watch(&session, true);
        let _off = curtain
            .begin_stream(other.launch.id.clone(), &Config::default(), None, dir)
            .watch(&other, true);
        let now = Instant::now();
        curtain.tick_at(&f.host, now);
        assert!(curtain.snapshot(true).coverage_complete);
        if let Some(ActiveCurtain::Fake(fake)) = &mut curtain.lock().handle {
            fake.monitors = 1;
        }
        let snap = curtain.snapshot(true);
        assert_eq!((snap.monitors_covered, snap.monitors_total), (1, 2));
        assert!(!snap.active && !snap.coverage_complete);
        curtain.tick_at(&f.host, now);
        assert!(
            session
                .launch
                .warnings
                .snapshot()
                .iter()
                .any(|w| w.code == "privacy_curtain")
        );
        curtain.set_mode_for(Some(&session.launch.id), PrivacyCurtainMode::Off, dir);
        curtain.tick_at(&f.host, now + Duration::from_secs(4));
        assert!(!session.stopping());
        assert!(session.launch.warnings.snapshot().is_empty());
        curtain.set_mode_for(Some(&session.launch.id), PrivacyCurtainMode::Poster, dir);
        let late = f.session(f.client(0), Role::Stream);
        let _late = curtain
            .begin_stream(late.launch.id.clone(), &Config::default(), None, dir)
            .watch(&late, true);
        curtain.emergency_dismiss(dir);
        curtain.tick_at(&f.host, now + Duration::from_secs(5));
        curtain.tick_at(&f.host, now + Duration::from_secs(8));
        assert!(session.stopping());
        assert!(session.failure().unwrap().contains("Privacy curtain"));
        for peer in [other, late] {
            assert!(!peer.stopping());
            assert!(peer.launch.warnings.snapshot().is_empty());
        }
    }

    #[test]
    fn overlapping_apply_drops_replaced_handle_outside_lock_and_checks_full_key() {
        let dir = TempDir::new("overlap");
        let entered = Arc::new(std::sync::Barrier::new(2));
        let proceed = Arc::new(std::sync::Barrier::new(2));
        let in_flight = Arc::new(AtomicUsize::new(0));
        let max_in_flight = Arc::new(AtomicUsize::new(0));
        let dropped_outside_lock = Arc::new(std::sync::atomic::AtomicBool::new(false));
        type CallbackLog = Arc<Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>>;
        let inner_slot: Arc<Mutex<Option<Arc<Mutex<Inner>>>>> = Arc::new(Mutex::new(None));
        let callbacks: CallbackLog = Arc::new(Mutex::new(vec![]));

        struct SerializingBackend {
            calls: AtomicUsize,
            entered: Arc<std::sync::Barrier>,
            proceed: Arc<std::sync::Barrier>,
            in_flight: Arc<AtomicUsize>,
            max_in_flight: Arc<AtomicUsize>,
            inner_slot: Arc<Mutex<Option<Arc<Mutex<Inner>>>>>,
            dropped_outside_lock: Arc<std::sync::atomic::AtomicBool>,
            callbacks: CallbackLog,
        }

        impl Backend for SerializingBackend {
            fn raise(
                &self,
                _desired: &DesiredCurtain,
                on_emergency: Arc<dyn Fn() + Send + Sync>,
                _cancelled: &dyn Fn() -> bool,
            ) -> anyhow::Result<ActiveCurtain> {
                let active = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_in_flight.fetch_max(active, Ordering::SeqCst);
                self.callbacks.lock().unwrap().push(on_emergency);
                let n = self.calls.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    // Pause the first raise while a second thread changes mode; `apply_lock`
                    // guarantees the second raise waits until this one finishes and drops first.
                    self.entered.wait();
                    self.proceed.wait();
                }
                self.in_flight.fetch_sub(1, Ordering::SeqCst);
                let inner_arc = self.inner_slot.lock().unwrap().clone().unwrap();
                let flag = Arc::clone(&self.dropped_outside_lock);
                Ok(ActiveCurtain::Fake(FakeCurtain {
                    monitors: (n + 1) as u32,
                    total: (n + 1) as u32,
                    on_drop: Some(Box::new(move || {
                        // Must not deadlock / fail try_lock when replaced.
                        let _guard = inner_arc
                            .try_lock()
                            .expect("replaced curtain handle must drop outside self.inner");
                        flag.store(true, Ordering::SeqCst);
                    })),
                }))
            }
        }

        let backend = Arc::new(SerializingBackend {
            calls: AtomicUsize::new(0),
            entered: Arc::clone(&entered),
            proceed: Arc::clone(&proceed),
            in_flight: Arc::clone(&in_flight),
            max_in_flight: Arc::clone(&max_in_flight),
            inner_slot: Arc::clone(&inner_slot),
            dropped_outside_lock: Arc::clone(&dropped_outside_lock),
            callbacks: Arc::clone(&callbacks),
        });
        let curtain = PrivacyCurtain::with_backend(backend);
        *inner_slot.lock().unwrap() = Some(Arc::clone(&curtain.inner));
        let config = Config::parse("privacy_curtain_mode = blank\n").unwrap();

        let c1 = curtain.clone_handle();
        let d1 = dir.path().to_path_buf();
        let cfg1 = config.clone();
        let t1 = std::thread::spawn(move || c1.begin_stream("s1".into(), &cfg1, None, &d1));

        entered.wait();
        // Concurrent live mode toggle while t1 is raising: updates state immediately, then
        // serializes behind apply_lock until t1 completes.
        let c2 = curtain.clone_handle();
        let d2 = dir.path().to_path_buf();
        let t2 = std::thread::spawn(move || c2.set_mode(PrivacyCurtainMode::Poster, &d2));
        // Let t2 enter state update before releasing t1.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while curtain.lock().state.desired().mode != PrivacyCurtainMode::Poster
            && std::time::Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        proceed.wait();
        let _g1 = t1.join().unwrap();
        let snap = t2.join().unwrap();

        assert_eq!(
            max_in_flight.load(Ordering::SeqCst),
            1,
            "at most one curtain raise may execute concurrently"
        );
        assert!(dropped_outside_lock.load(Ordering::SeqCst));
        assert!(snap.active);
        assert_eq!(snap.mode, PrivacyCurtainMode::Poster);

        // A stale emergency callback from the superseded curtain must not clobber the live one.
        let stale_cb = callbacks.lock().unwrap()[0].clone();
        stale_cb();
        assert!(curtain.snapshot(true).active);
        assert!(!curtain.snapshot(true).emergency_dismissed);

        // Stale desired key with a different captured_output must be ignored, not clobber
        // the live curtain.
        let before = curtain.snapshot(true).monitors_covered;
        let stale = DesiredCurtain {
            active: true,
            mode: PrivacyCurtainMode::Blank,
            image_path: None,
            captured_output: Some("\\\\.\\DISPLAY99".into()),
            emergency_dismissed: false,
        };
        curtain.apply_desired(&stale, dir.path());
        assert_eq!(curtain.snapshot(true).monitors_covered, before);
    }
}
