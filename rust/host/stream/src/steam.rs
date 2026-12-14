//! The Steam library sync, as in Vibepollo: apps for the installed or
//! recently played Steam games, with PNG covers, kept in step by a check
//! every 30 seconds while `steam_auto_sync` is on.
use crate::state::Shared;
use anyhow::{Result, bail};
use butterpollo_session::{
    state::App,
    steam::{self, Game, Settings},
};
use serde_json::{Value, json};
use std::{
    cell::Cell,
    collections::{BTreeSet, HashMap},
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime},
};

/// Re-warn at most this often when the exact same set of Steam libraries/apps stays unreadable.
const INCOMPLETE_WARN_INTERVAL: Duration = Duration::from_secs(6 * 3600);

type UnreadableKey = (Vec<PathBuf>, BTreeSet<u32>, bool);

#[derive(Default)]
struct IncompleteWarnState {
    last: Option<(UnreadableKey, Instant)>,
}

impl IncompleteWarnState {
    fn should_warn(
        &mut self,
        now: Instant,
        incomplete: bool,
        libraries: &[PathBuf],
        apps: &BTreeSet<u32>,
        unreadable_shortcuts: bool,
    ) -> bool {
        if !incomplete {
            self.last = None;
            return false;
        }
        let mut sorted_libs = libraries.to_vec();
        sorted_libs.sort();
        sorted_libs.dedup();
        let key = (sorted_libs, apps.clone(), unreadable_shortcuts);
        if let Some((prev_key, prev_at)) = &self.last
            && *prev_key == key
            && now.saturating_duration_since(*prev_at) < INCOMPLETE_WARN_INTERVAL
        {
            return false;
        }
        self.last = Some((key, now));
        true
    }
}

static INCOMPLETE_WARN: LazyLock<Mutex<IncompleteWarnState>> = LazyLock::new(Default::default);

pub struct Outcome {
    pub changed: bool,
    pub games: usize,
    pub importable: usize,
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}
/// The installed games, or why there are none to read.
pub fn catalog(settings: &Settings) -> Result<(Vec<PathBuf>, steam::Discovery)> {
    if !settings.enabled {
        bail!("Steam integration is disabled");
    }
    let roots = butterpollo_win_io::steam::roots();
    if roots.is_empty() {
        bail!("Steam installation was not found");
    }
    let discovery = steam::discover_checked_with(&roots, settings.include_shortcuts);
    Ok((roots, discovery))
}
/// Sync the managed Steam apps now.
pub fn sync(h: &Shared) -> Result<Outcome> {
    let _sync = SYNC.lock().unwrap_or_else(PoisonError::into_inner);
    sync_inner(h)
}
fn sync_inner(h: &Shared) -> Result<Outcome> {
    let settings = Settings::from_config(&h.config.read().unwrap());
    let (_, discovery) = butterpollo_win_io::library::in_background(|| catalog(&settings))?;
    sync_beside(
        h,
        &settings,
        &discovery,
        crate::playnite::syncs_launchers(h),
    )
}
/// While Playnite syncs the library its export brings the Steam games too, so the Steam
/// sync stands aside as the other launchers' does and no game is added twice.
fn sync_beside(
    h: &Shared,
    settings: &Settings,
    discovery: &steam::Discovery,
    playnite: bool,
) -> Result<Outcome> {
    if playnite {
        return Ok(Outcome {
            changed: false,
            games: discovery.games.len(),
            importable: discovery
                .games
                .iter()
                .filter(|g| {
                    (!g.shortcut || settings.include_shortcuts)
                        && steam::importable(g, settings.include_tools)
                })
                .count(),
        });
    }
    sync_catalog(h, settings, discovery)
}
fn sync_catalog(h: &Shared, settings: &Settings, discovery: &steam::Discovery) -> Result<Outcome> {
    let games = &discovery.games;
    let selected = steam::select(games, settings, now());
    // Covers are prepared up to the pass's download cap and deadline; the rest get
    // none this pass and are retried on the next (see [`CoverBudget`]).
    let budget = CoverBudget::new(COVER_DOWNLOADS_PER_PASS, COVER_PASS_BUDGET);
    let covers: HashMap<u32, PathBuf> = selected
        .iter()
        .take_while(|_| !budget.expired())
        .filter_map(|game| cover(h, game, &budget).map(|path| (game.appid, path)))
        .collect();
    let warn_incomplete = {
        let mut state = INCOMPLETE_WARN
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        state.should_warn(
            Instant::now(),
            discovery.incomplete || discovery.unreadable_shortcuts,
            &discovery.unreadable_libraries,
            &discovery.unreadable_apps,
            discovery.unreadable_shortcuts,
        )
    };
    if warn_incomplete {
        tracing::warn!(
            unreadable_libraries = ?discovery.unreadable_libraries,
            unreadable_apps = ?discovery.unreadable_apps,
            unreadable_shortcuts = discovery.unreadable_shortcuts,
            "some Steam libraries could not be read; keeping synced entries from those libraries"
        );
    } else if discovery.incomplete || discovery.unreadable_shortcuts {
        tracing::debug!(
            unreadable_libraries = ?discovery.unreadable_libraries,
            unreadable_apps = ?discovery.unreadable_apps,
            unreadable_shortcuts = discovery.unreadable_shortcuts,
            "some Steam libraries could not be read; keeping synced entries from those libraries"
        );
    }
    let changed = update_library(h, |apps, document| {
        let dismissed = crate::library::dismissed(document);
        steam::reconcile_checked(apps, &selected, settings, &covers, &dismissed, discovery)
    })?;
    if changed {
        tracing::info!(selected = selected.len(), "Steam library synced");
    }
    Ok(Outcome {
        changed,
        games: games.len(),
        importable: games
            .iter()
            .filter(|g| {
                (!g.shortcut || settings.include_shortcuts)
                    && steam::importable(g, settings.include_tools)
            })
            .count(),
    })
}
/// Change the app library as JSON and save it when `change` reports a change.
pub fn update_apps(h: &Shared, change: impl FnOnce(&mut Vec<Value>) -> bool) -> Result<bool> {
    update_library(h, |apps, _| change(apps))
}
/// [`update_apps`] that may also change the app document's other fields, such as the launcher
/// sync's list of deleted games. Its `apps` field is replaced by the changed list.
pub fn update_library(
    h: &Shared,
    change: impl FnOnce(&mut Vec<Value>, &mut Value) -> bool,
) -> Result<bool> {
    // A sync changes the library as it is on disk, not one another program has since replaced.
    h.reload_apps();
    let dropped = {
        let mut apps = h.apps.write().unwrap();
        let mut document = h.app_document.read().unwrap().clone();
        let mut values = match serde_json::to_value(&*apps)? {
            Value::Array(values) => values,
            _ => vec![],
        };
        if !change(&mut values, &mut document) {
            return Ok(false);
        }
        let mut next: Vec<App> = serde_json::from_value(Value::Array(values))?;
        h.assign_apps(&mut next)?;
        document["apps"] = serde_json::to_value(&next)?;
        let dropped = crate::neural::dropped(&apps, &next);
        // Persist while `apps` is write-locked (honoring `Host::save_apps`'s locking contract)
        // and before swapping in-memory state so a save failure leaves memory untouched.
        h.save_apps(&document)?;
        *apps = next;
        *h.app_document.write().unwrap() = document;
        h.config_version
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        dropped
    };
    // An uninstalled game the sync dropped loses the mod as a deleted one
    // does, after the apps are unlocked: the removal runs a helper process.
    crate::neural::remove_dropped(h, &dropped);
    Ok(true)
}
/// Artwork downloads one sync pass may still make, and the moment the pass stops
/// preparing covers: a pass of many games must not hold the sync (and its lock) for
/// two ten-second downloads per game. A cover deferred by the budget is retried on
/// the next pass, with no failure marker written for a download never tried.
pub(crate) struct CoverBudget {
    downloads: Cell<usize>,
    deadline: Instant,
}
/// Downloads one cover pass may make, as SteamGridDB's per-pass cap.
pub(crate) const COVER_DOWNLOADS_PER_PASS: usize = 8;
/// How long one cover pass may spend preparing covers before the rest wait.
pub(crate) const COVER_PASS_BUDGET: Duration = Duration::from_secs(90);
impl CoverBudget {
    pub(crate) fn new(downloads: usize, within: Duration) -> Self {
        Self {
            downloads: Cell::new(downloads),
            deadline: Instant::now() + within,
        }
    }
    /// One on-demand cover (the games endpoint): its two store-portrait tries.
    fn single() -> Self {
        Self::new(2, Duration::from_secs(30))
    }
    pub(crate) fn expired(&self) -> bool {
        Instant::now() >= self.deadline
    }
    /// Whether a download may go ahead now, spending one of the pass's downloads.
    pub(crate) fn allow_download(&self) -> bool {
        if self.expired() || self.downloads.get() == 0 {
            return false;
        }
        self.downloads.set(self.downloads.get() - 1);
        true
    }
}
/// The game's cover as a PNG in the profile's covers folder. A missing or
/// small local portrait is replaced by Steam's 600x900 store image.
/// User-controlled Steam artwork/icon/grid files are inspected and read while
/// impersonating the active session user when running as SYSTEM so SYSTEM never
/// discloses admin/SYSTEM-only files to unprivileged users.
fn file_stat(path: &Path) -> Option<(u64, u64)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    Some((meta.len(), modified))
}

fn cover(h: &Shared, game: &Game, budget: &CoverBudget) -> Option<PathBuf> {
    cover_with(
        h,
        game,
        budget,
        |path| {
            butterpollo_win_io::steam::stat_user_artwork(
                path,
                butterpollo_win_graphics::image::MAX_SOURCE_BYTES,
            )
        },
        |path| {
            butterpollo_win_io::steam::read_user_artwork(
                path,
                butterpollo_win_graphics::image::MAX_SOURCE_BYTES,
            )
        },
        |bytes| butterpollo_win_graphics::image::dimensions_bytes(bytes).ok(),
        store_portrait,
        |bytes, png| butterpollo_win_graphics::image::to_png_bytes(bytes, png).map(|_| ()),
        |src, png| butterpollo_win_graphics::image::to_png(src, png).map(|_| ()),
    )
}

#[allow(clippy::too_many_arguments)]
fn cover_with(
    h: &Shared,
    game: &Game,
    budget: &CoverBudget,
    stat_user: impl Fn(&Path) -> Option<(u64, u64)>,
    read_user: impl Fn(&Path) -> Option<Vec<u8>>,
    dim_bytes: impl Fn(&[u8]) -> Option<(u32, u32)>,
    portrait: impl Fn(&Path, u32, Option<&Path>, &CoverBudget) -> Option<PathBuf>,
    to_png_bytes: impl FnOnce(&[u8], &Path) -> Result<()>,
    to_png: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Option<PathBuf> {
    let folder = h.directory.join("covers");
    let png = folder.join(format!("steam_{}.png", game.appid));
    let meta = folder.join(format!("steam_{}.png.meta", game.appid));
    let local = game.artwork().map(Path::to_owned);
    let local_stat = local.as_deref().and_then(&stat_user);
    let local_tag = match (local.as_deref(), local_stat) {
        (Some(path), Some((size, modified))) => {
            format!("local={}|{}|{}\n", path.display(), size, modified)
        }
        (Some(path), None) => format!("local={}|missing\n", path.display()),
        (None, _) => "local=none\n".to_owned(),
    };
    let saved_meta = png
        .is_file()
        .then(|| std::fs::read_to_string(&meta).ok())
        .flatten();
    if let (Some(saved), Some(local_path), Some((size, modified))) =
        (saved_meta.as_deref(), local.as_deref(), local_stat)
    {
        let stamp = format!(
            "version=2\npath={}\nsize={size}\nmtime={modified}\n{local_tag}portrait=ok\n",
            local_path.display(),
        );
        if saved == stamp {
            return Some(png);
        }
    }
    if !game.shortcut
        && let Some(saved) = saved_meta.as_deref()
    {
        let cached_portrait = folder.join(format!("steam_{}_600x900_2x.jpg", game.appid));
        let cached_portrait_meta = folder.join(format!("steam_{}_600x900_2x.jpg.meta", game.appid));
        if cached_portrait.is_file()
            && let Some((psz, pmt)) = file_stat(&cached_portrait)
        {
            let portrait_stamp = format!("version=1\nsize={psz}\nmtime={pmt}\n");
            let expected = format!(
                "version=2\npath={}\nsize={psz}\nmtime={pmt}\n{local_tag}portrait=ok\n",
                cached_portrait.display(),
            );
            if saved == expected
                && std::fs::read_to_string(&cached_portrait_meta).is_ok_and(|s| s == portrait_stamp)
            {
                return Some(png);
            }
        }
    }

    let mut source = local.clone();
    let mut user_sourced = source.is_some();
    let mut local_bytes: Option<Vec<u8>> = None;
    let small = if !game.shortcut {
        let small = match local.as_deref() {
            None => true,
            Some(path) => {
                local_bytes = read_user(path);
                local_bytes
                    .as_deref()
                    .and_then(&dim_bytes)
                    .is_some_and(|(w, h)| w < 600 || h < 900)
            }
        };
        if small && let Some(download) = portrait(&folder, game.appid, source.as_deref(), budget) {
            source = Some(download);
            user_sourced = false;
        }
        small
    } else {
        false
    };
    let Some(source) = source else {
        return png.is_file().then_some(png);
    };
    let Some((size, modified)) = (if user_sourced {
        local_stat
    } else {
        file_stat(&source)
    }) else {
        return png.is_file().then_some(png);
    };
    let portrait_state = if game.shortcut || !user_sourced || !small {
        "ok"
    } else {
        "pending"
    };
    let stamp = format!(
        "version=2\npath={}\nsize={size}\nmtime={modified}\n{local_tag}portrait={portrait_state}\n",
        source.display(),
    );
    if saved_meta.as_deref() == Some(stamp.as_str()) {
        return Some(png);
    }
    let converted = if user_sourced {
        let Some(bytes) = local_bytes.or_else(|| read_user(&source)) else {
            return png.is_file().then_some(png);
        };
        to_png_bytes(&bytes, &png)
    } else {
        to_png(&source, &png)
    };
    match converted {
        Ok(()) => {
            let _ = butterpollo_session::state::atomic_write(&meta, stamp.as_bytes());
            Some(png)
        }
        Err(error) => {
            tracing::debug!(error = %format!("{error:#}"), appid = game.appid, "Steam cover conversion failed");
            png.is_file().then_some(png)
        }
    }
}
/// How long a store portrait whose download failed `failures` times in a row is left alone.
/// Steam has none for many tools and older games, so asking every ten minutes finds nothing
/// for as long as the game is installed: ten minutes, an hour, then a day.
pub(crate) fn portrait_retry_after(failures: u32) -> Duration {
    Duration::from_secs(match failures {
        0 | 1 => 600,
        2 => 3600,
        _ => 86_400,
    })
}
/// The failures a `.failed` marker counts. One written before the count was kept is empty: one.
pub(crate) fn portrait_failures(marker: &[u8]) -> u32 {
    std::str::from_utf8(marker)
        .ok()
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(1)
}
/// One client for every artwork download, so a sync of many games sets TLS up once.
static ARTWORK_CLIENT: std::sync::LazyLock<Result<reqwest::Client, String>> =
    std::sync::LazyLock::new(|| {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(10))
            .user_agent("Rubylight-Steam-Artwork/1.0")
            .build()
            .map_err(|error| error.to_string())
    });
/// One artwork download of at most 16 MiB, from a blocking thread of the host's runtime (the
/// syncs run on one), with the shared client: no redirects, three seconds to connect and ten
/// in all.
pub(crate) fn download_artwork(url: &str) -> Result<Vec<u8>> {
    let client = ARTWORK_CLIENT
        .as_ref()
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    let runtime = tokio::runtime::Handle::try_current()
        .map_err(|_| anyhow::anyhow!("artwork downloads need the host's runtime"))?;
    runtime.block_on(async {
        let mut response = client.get(url).send().await?.error_for_status()?;
        if response.content_length().is_some_and(|n| n > 16 << 20) {
            bail!("The artwork is too large");
        }
        // Read chunk by chunk: an answer without a length stops at the limit too,
        // instead of being read in full first.
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await? {
            if (bytes.len() + chunk.len()) as u64 > 16 << 20 {
                bail!("The artwork is too large");
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    })
}
/// Steam's portrait store image, downloaded once into the covers folder. When
/// the fixed CDN path fails, the hashed folder of the local cover is tried. A
/// failed download is retried after [`portrait_retry_after`].
fn store_portrait(
    folder: &Path,
    appid: u32,
    local: Option<&Path>,
    budget: &CoverBudget,
) -> Option<PathBuf> {
    store_portrait_with(folder, appid, local, budget, |path| {
        butterpollo_win_graphics::image::dimensions(path).is_ok_and(|(w, h)| w >= 600 && h >= 900)
    })
}

fn store_portrait_with(
    folder: &Path,
    appid: u32,
    local: Option<&Path>,
    budget: &CoverBudget,
    valid: impl Fn(&Path) -> bool,
) -> Option<PathBuf> {
    let file = folder.join(format!("steam_{appid}_600x900_2x.jpg"));
    let file_meta = folder.join(format!("steam_{appid}_600x900_2x.jpg.meta"));
    let write_portrait_meta = |path: &Path| {
        if let Some((size, modified)) = file_stat(path) {
            let stamp = format!("version=1\nsize={size}\nmtime={modified}\n");
            let _ = butterpollo_session::state::atomic_write(&file_meta, stamp.as_bytes());
        }
    };
    if file.is_file() {
        if let Some((size, modified)) = file_stat(&file) {
            let stamp = format!("version=1\nsize={size}\nmtime={modified}\n");
            if std::fs::read_to_string(&file_meta).is_ok_and(|saved| saved == stamp) {
                return Some(file);
            }
        }
        if valid(&file) {
            write_portrait_meta(&file);
            return Some(file);
        }
    }
    let failed = folder.join(format!("steam_{appid}_600x900_2x.jpg.failed"));
    let failures = std::fs::read(&failed).map_or(0, |marker| portrait_failures(&marker));
    if failures > 0
        && std::fs::metadata(&failed)
            .and_then(|m| m.modified())
            .is_ok_and(|at| {
                at.elapsed()
                    .is_ok_and(|age| age < portrait_retry_after(failures))
            })
    {
        return None;
    }
    // This pass's download budget spent: no try, and no failure marker for a
    // download never made; the next pass retries it.
    if !budget.allow_download() {
        return None;
    }
    let download = download_artwork;
    let hashed = local.and_then(|path| steam::hashed_store_portrait_url(appid, path));
    let bytes = download(&steam::store_portrait_url(appid)).or_else(|error| match &hashed {
        Some(url) => download(url),
        None => Err(error),
    });
    let result = bytes.and_then(|bytes| {
        std::fs::create_dir_all(folder)?;
        butterpollo_session::state::atomic_write(&file, &bytes)?;
        if !valid(&file) {
            let _ = std::fs::remove_file(&file);
            bail!("Steam artwork is smaller than 600x900");
        }
        Ok(())
    });
    match result {
        Ok(()) => {
            write_portrait_meta(&file);
            let _ = std::fs::remove_file(&failed);
            Some(file)
        }
        Err(error) => {
            tracing::debug!(error = %format!("{error:#}"), appid, "Steam store artwork unavailable");
            let _ = std::fs::create_dir_all(folder);
            // Only an answer counts towards the longer waits: a PC that was offline asks
            // again in ten minutes, as before.
            let answered = error
                .downcast_ref::<reqwest::Error>()
                .is_none_or(|error| error.status().is_some());
            let failures = if answered {
                failures.saturating_add(1)
            } else {
                failures.max(1)
            };
            let _ = std::fs::write(&failed, failures.to_string());
            None
        }
    }
}
/// What the files a sync reads look like now, so a step repeats only when its input
/// changed: the settings, the library stamp ([`steam::library_stamp`]: manifest names,
/// each library's `common` folder time, the collections and the shortcuts), the library
/// list and the app cache. A manifest's content is not stamped: a download rewrites it
/// constantly, and reading it every few seconds started a full sync every 30 seconds
/// for the whole download. An install, removal, shortcut edit or collection edit moves
/// the stamp; play history and artwork contents are picked up by the five-minute sync
/// the watch keeps regardless.
fn fingerprint(settings: &Settings, roots: &[PathBuf]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    format!("{settings:?}").hash(&mut hasher);
    steam::library_stamp(roots).hash(&mut hasher);
    let mut stamp = |path: &Path| {
        path.hash(&mut hasher);
        if let Ok(metadata) = std::fs::symlink_metadata(path) {
            #[cfg(windows)]
            let is_reparse = {
                use std::os::windows::fs::MetadataExt;
                metadata.file_type().is_symlink() || (metadata.file_attributes() & 0x400) != 0
            };
            #[cfg(not(windows))]
            let is_reparse = metadata.file_type().is_symlink();
            if !is_reparse {
                metadata.len().hash(&mut hasher);
                metadata.modified().ok().hash(&mut hasher);
            }
        }
    };
    for root in roots {
        let Some(apps) = steam::steamapps(root) else {
            continue;
        };
        stamp(&apps.join("libraryfolders.vdf"));
        stamp(&root.join("appcache").join("appinfo.vdf"));
    }
    hasher.finish()
}
const WATCH_ERROR_BACKOFF_BASE: Duration = Duration::from_secs(30);
const WATCH_ERROR_BACKOFF_CAP: Duration = Duration::from_secs(300);

struct Watch {
    fingerprint: u64,
    synced: Option<Instant>,
    failed: Option<(u64, Instant, u32)>,
}

impl Watch {
    fn is_due(&self, current: u64, now: Instant) -> bool {
        if let Some((failed_fp, failed_at, failures)) = self.failed
            && failed_fp == current
        {
            let shift = failures.saturating_sub(1).min(4);
            let wait = WATCH_ERROR_BACKOFF_BASE
                .saturating_mul(1u32 << shift)
                .min(WATCH_ERROR_BACKOFF_CAP);
            return now.saturating_duration_since(failed_at) >= wait;
        }
        self.fingerprint != current
            || self
                .synced
                .is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(300))
    }

    fn record_ok(&mut self, current: u64, now: Instant) {
        self.fingerprint = current;
        self.synced = Some(now);
        self.failed = None;
    }

    fn record_err(&mut self, current: u64, now: Instant) {
        let failures = match self.failed {
            Some((fp, _, count)) if fp == current => count.saturating_add(1),
            _ => 1,
        };
        self.failed = Some((current, now, failures));
    }
}

static WATCH: Mutex<Watch> = Mutex::new(Watch {
    fingerprint: 0,
    synced: None,
    failed: None,
});
static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static SYNC: Mutex<()> = Mutex::new(());

/// Panic-safe RAII guard ensuring `RUNNING` clears even if a sync panics.
struct RunningGuard(&'static std::sync::atomic::AtomicBool);

impl RunningGuard {
    fn acquire(flag: &'static std::sync::atomic::AtomicBool) -> Option<Self> {
        (!flag.swap(true, std::sync::atomic::Ordering::AcqRel)).then_some(Self(flag))
    }
}

impl Drop for RunningGuard {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}

/// Steam's install folders for one housekeeping tick, looked up when the first check asks.
pub type Roots = std::cell::LazyCell<Vec<PathBuf>>;
/// The auto-sync check: sync when the Steam files or settings changed, and
/// at least every five minutes to retry artwork. Deferred while streaming.
pub fn watch(h: &Shared, roots: &Roots) {
    if crate::updater::streaming(h) {
        return;
    }
    let settings = Settings::from_config(&h.config.read().unwrap());
    if !settings.enabled || !settings.auto_sync {
        return;
    }
    let Some(_running) = RunningGuard::acquire(&RUNNING) else {
        return;
    };
    let Ok(_sync) = SYNC.try_lock() else {
        return;
    };
    let current = butterpollo_win_io::library::in_background(|| fingerprint(&settings, roots));
    let now = Instant::now();
    let due = WATCH.lock().unwrap().is_due(current, now);
    if due {
        match sync_inner(h) {
            Ok(_) => {
                WATCH.lock().unwrap().record_ok(current, Instant::now());
            }
            Err(error) => {
                tracing::debug!(error = %format!("{error:#}"), "Steam auto-sync skipped");
                WATCH.lock().unwrap().record_err(current, Instant::now());
            }
        }
    }
}
/// `/api/steam/status`.
pub fn status(h: &Shared) -> Value {
    let settings = Settings::from_config(&h.config.read().unwrap());
    let roots = butterpollo_win_io::steam::roots();
    let games = if roots.is_empty() {
        vec![]
    } else {
        steam::discover_checked_with(&roots, settings.include_shortcuts).games
    };
    let installed: Vec<&Game> = games.iter().filter(|g| g.installed).collect();
    let importable = installed
        .iter()
        .filter(|g| {
            (!g.shortcut || settings.include_shortcuts)
                && steam::importable(g, settings.include_tools)
        })
        .count();
    let tools = installed
        .iter()
        .filter(|g| !steam::importable(g, false))
        .count();
    let excluded = installed
        .iter()
        .filter(|g| steam::is_excluded(g, &settings.exclusions))
        .count();
    json!({
        "status": true,
        "provider": "steam",
        "enabled": settings.enabled,
        "forced": false,
        "available": !roots.is_empty(),
        "roots": roots,
        "game_count": installed.len(),
        "importable_game_count": importable,
        "tool_game_count": tools,
        "excluded_game_count": excluded,
        "selected_game_count": steam::select(&games, &settings, now()).len(),
        "exclude_games": settings.exclusions.iter().map(|(id, name)| json!({"id": id, "name": name})).collect::<Vec<_>>(),
        "auto_sync": settings.auto_sync,
        "sync_all_installed": settings.sync_all_installed,
        "recent_games": settings.recent_games,
        "recent_max_age_days": settings.recent_max_age_days,
        "autosync_remove_uninstalled": settings.remove_uninstalled,
        "include_tools": settings.include_tools,
        "include_shortcuts": settings.include_shortcuts,
        "playnite_available": false,
    })
}
/// `/api/steam/games`, optionally one app with its cover prepared.
pub fn games(h: &Shared, appid: Option<u32>) -> Result<Value> {
    let settings = Settings::from_config(&h.config.read().unwrap());
    let (_, discovery) = catalog(&settings)?;
    let games = &discovery.games;
    let selected: Vec<u32> = steam::select(games, &settings, now())
        .iter()
        .map(|g| g.appid)
        .collect();
    let list: Vec<Value> = games
        .iter()
        .filter(|g| appid.is_none_or(|id| id == g.appid))
        .map(|game| {
            let cover = appid.and_then(|_| cover(h, game, &CoverBudget::single()));
            let path = |p: &Option<PathBuf>| p.as_ref().map(|p| p.to_string_lossy().into_owned());
            let importable = (!game.shortcut || settings.include_shortcuts)
                && steam::importable(game, settings.include_tools);
            let excluded = steam::is_excluded(game, &settings.exclusions);
            json!({
                "appid": game.appid,
                "steam_id": game.appid.to_string(),
                "stable_id": format!("steam:{}", game.appid),
                "name": game.name,
                "install_dir": game.install_dir,
                "library_path": game.library_path,
                "icon_path": path(&game.icon_path),
                "header_path": path(&game.header_path),
                "portrait_path": path(&game.portrait_path),
                "artwork_path": game.artwork(),
                "artwork_client_path": cover,
                "app_type": game.app_type,
                "shortcut": game.shortcut,
                "installed": game.installed,
                "last_played": game.last_played,
                "playtime_minutes": game.playtime_minutes,
                "importable": importable,
                "excluded": excluded,
                "selected": selected.contains(&game.appid),
                "launch_uri": steam::launch_uri(game),
            })
        })
        .collect();
    Ok(json!({"status": true, "enabled": settings.enabled, "games": list}))
}
/// `/api/steam/launch`: start an installed game on this PC through Steam.
pub fn launch(h: &Shared, appid: u32) -> Result<Value> {
    let _transition = h.launch_transition.lock().unwrap();
    if crate::updater::installing(h) {
        bail!("Rubylight is installing an update");
    }
    let settings = Settings::from_config(&h.config.read().unwrap());
    let (_, discovery) = catalog(&settings)?;
    let Some(game) = discovery
        .games
        .iter()
        .find(|g| g.appid == appid && g.installed)
    else {
        bail!("Steam game {appid} is not installed");
    };
    if (game.shortcut && !settings.include_shortcuts)
        || !steam::importable(game, settings.include_tools)
        || steam::is_excluded(game, &settings.exclusions)
    {
        bail!("Steam app {appid} is excluded");
    }
    let environment = butterpollo_win_io::process::user_environment()?;
    butterpollo_win_io::process::Process::shell_detached(
        &steam::launch_command_for(game),
        None,
        false,
        &environment,
    )?;
    Ok(json!({"status": true, "launch_uri": steam::launch_uri(game)}))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod hsc13_tests {
    use super::*;
    use crate::state::test_support::Fixture;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn make_bmp(width: u32, height: u32) -> Vec<u8> {
        let mut bmp = vec![0u8; 54 + (width * height * 3) as usize];
        let size = bmp.len() as u32;
        bmp[..2].copy_from_slice(b"BM");
        bmp[2..6].copy_from_slice(&size.to_le_bytes());
        bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        bmp[18..22].copy_from_slice(&width.to_le_bytes());
        bmp[22..26].copy_from_slice(&height.to_le_bytes());
        bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
        bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
        bmp
    }

    #[test]
    fn cover_and_store_portrait_hit_meta_without_reading_or_decoding_image_bytes() {
        let f = Fixture::new();
        let grid = f.host.directory.join("grid");
        std::fs::create_dir_all(&grid).unwrap();
        let local_path = grid.join("local.bmp");
        std::fs::write(&local_path, make_bmp(600, 900)).unwrap();

        let game = Game {
            appid: 777,
            name: "Sample".into(),
            portrait_path: Some(local_path.clone()),
            installed: true,
            ..Default::default()
        };
        let budget = CoverBudget::new(10, Duration::from_secs(60));
        let reads = AtomicUsize::new(0);
        let decodes = AtomicUsize::new(0);

        let stat_user = |p: &Path| file_stat(p);
        let read_user = |p: &Path| {
            reads.fetch_add(1, Ordering::Relaxed);
            std::fs::read(p).ok()
        };
        let dim_bytes = |b: &[u8]| {
            decodes.fetch_add(1, Ordering::Relaxed);
            butterpollo_win_graphics::image::dimensions_bytes(b).ok()
        };

        let png = cover_with(
            &f.host,
            &game,
            &budget,
            stat_user,
            read_user,
            dim_bytes,
            |_, _, _, _| None,
            |_, out| {
                std::fs::create_dir_all(out.parent().unwrap())?;
                std::fs::write(out, b"png")?;
                Ok(())
            },
            |_, _| unreachable!(),
        )
        .unwrap();
        assert!(png.is_file());
        assert_eq!(reads.load(Ordering::Relaxed), 1);
        assert_eq!(decodes.load(Ordering::Relaxed), 1);

        // Second pass with unchanged source hits `.meta` before reading or decoding.
        let png2 = cover_with(
            &f.host,
            &game,
            &budget,
            stat_user,
            read_user,
            dim_bytes,
            |_, _, _, _| unreachable!("portrait fallback should not run on local meta hit"),
            |_, _| unreachable!("should not re-encode on meta hit"),
            |_, _| unreachable!(),
        )
        .unwrap();
        assert_eq!(png2, png);
        assert_eq!(reads.load(Ordering::Relaxed), 1);
        assert_eq!(decodes.load(Ordering::Relaxed), 1);

        // Cached store portrait hits `.jpg.meta` without re-decoding image dimensions.
        let covers = f.host.directory.join("covers");
        let portrait_file = covers.join("steam_888_600x900_2x.jpg");
        std::fs::write(&portrait_file, make_bmp(600, 900)).unwrap();
        let valid_calls = AtomicUsize::new(0);
        let first = store_portrait_with(&covers, 888, None, &budget, |_| {
            valid_calls.fetch_add(1, Ordering::Relaxed);
            true
        })
        .unwrap();
        assert_eq!(first, portrait_file);
        assert_eq!(valid_calls.load(Ordering::Relaxed), 1);
        let second = store_portrait_with(&covers, 888, None, &budget, |_| {
            valid_calls.fetch_add(1, Ordering::Relaxed);
            true
        })
        .unwrap();
        assert_eq!(second, portrait_file);
        assert_eq!(
            valid_calls.load(Ordering::Relaxed),
            1,
            "second portrait lookup must hit .meta without decoding dimensions"
        );
    }

    #[test]
    fn small_local_cover_keeps_portrait_pending_and_upgrades_on_later_pass() {
        let f = Fixture::new();
        let grid = f.host.directory.join("grid");
        std::fs::create_dir_all(&grid).unwrap();
        let header_path = grid.join("header.bmp");
        std::fs::write(&header_path, make_bmp(460, 215)).unwrap();

        let game = Game {
            appid: 999,
            name: "Game 9".into(),
            header_path: Some(header_path.clone()),
            installed: true,
            ..Default::default()
        };
        let budget = CoverBudget::new(10, Duration::from_secs(60));
        let stat_user = |p: &Path| file_stat(p);
        let read_user = |p: &Path| std::fs::read(p).ok();
        let dim_bytes = |b: &[u8]| butterpollo_win_graphics::image::dimensions_bytes(b).ok();

        // Pass 1: portrait download unavailable (budget exhausted / offline); falls back to local header.
        let portrait_tries = AtomicUsize::new(0);
        let encodes = AtomicUsize::new(0);
        let png = cover_with(
            &f.host,
            &game,
            &budget,
            stat_user,
            read_user,
            dim_bytes,
            |_, _, _, _| {
                portrait_tries.fetch_add(1, Ordering::Relaxed);
                None
            },
            |_, out| {
                encodes.fetch_add(1, Ordering::Relaxed);
                std::fs::create_dir_all(out.parent().unwrap())?;
                std::fs::write(out, b"fallback-png")?;
                Ok(())
            },
            |_, _| unreachable!(),
        )
        .unwrap();
        let meta_path = f.host.directory.join("covers/steam_999.png.meta");
        assert!(
            std::fs::read_to_string(&meta_path)
                .unwrap()
                .contains("portrait=pending\n")
        );
        assert_eq!(portrait_tries.load(Ordering::Relaxed), 1);
        assert_eq!(encodes.load(Ordering::Relaxed), 1);

        // Pass 2: portrait=pending must NOT fast-return; retries portrait without re-encoding fallback PNG.
        let png2 = cover_with(
            &f.host,
            &game,
            &budget,
            stat_user,
            read_user,
            dim_bytes,
            |_, _, _, _| {
                portrait_tries.fetch_add(1, Ordering::Relaxed);
                None
            },
            |_, _| unreachable!("unchanged pending fallback must skip redundant PNG re-encode"),
            |_, _| unreachable!(),
        )
        .unwrap();
        assert_eq!(png2, png);
        assert_eq!(portrait_tries.load(Ordering::Relaxed), 2);

        // Pass 3: Store portrait becomes available and upgrades the cover to portrait=ok.
        let covers = f.host.directory.join("covers");
        let portrait_file = covers.join("steam_999_600x900_2x.jpg");
        std::fs::write(&portrait_file, make_bmp(600, 900)).unwrap();
        let downloaded = store_portrait_with(&covers, 999, None, &budget, |_| true).unwrap();
        let png3 = cover_with(
            &f.host,
            &game,
            &budget,
            stat_user,
            read_user,
            dim_bytes,
            |_, _, _, _| {
                portrait_tries.fetch_add(1, Ordering::Relaxed);
                Some(downloaded.clone())
            },
            |_, _| unreachable!(),
            |_, out| {
                encodes.fetch_add(1, Ordering::Relaxed);
                std::fs::write(out, b"store-portrait-png")?;
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(png3, png);
        assert_eq!(portrait_tries.load(Ordering::Relaxed), 3);
        assert_eq!(encodes.load(Ordering::Relaxed), 2);
        assert_eq!(std::fs::read(&png3).unwrap(), b"store-portrait-png");
        assert!(
            std::fs::read_to_string(&meta_path)
                .unwrap()
                .contains("portrait=ok\n")
        );

        // Pass 4: upgraded cover with portrait=ok hits fast path without reading or probing portrait.
        let png4 = cover_with(
            &f.host,
            &game,
            &budget,
            stat_user,
            |_| unreachable!("portrait=ok fast path must skip local read"),
            |_| unreachable!("portrait=ok fast path must skip decode"),
            |_, _, _, _| unreachable!("portrait=ok fast path must skip portrait probe"),
            |_, _| unreachable!(),
            |_, _| unreachable!(),
        )
        .unwrap();
        assert_eq!(png4, png);

        // Non-Steam shortcuts with small local art still mark portrait=ok immediately.
        let shortcut = Game {
            appid: 0x8000_0777,
            name: "Shortcut".into(),
            header_path: Some(header_path),
            installed: true,
            shortcut: true,
            ..Default::default()
        };
        let sc_png = cover_with(
            &f.host,
            &shortcut,
            &budget,
            stat_user,
            read_user,
            |_| unreachable!("shortcut must not probe dimensions"),
            |_, _, _, _| unreachable!("shortcut must not fetch store portrait"),
            |_, out| {
                std::fs::write(out, b"shortcut-png")?;
                Ok(())
            },
            |_, _| unreachable!(),
        )
        .unwrap();
        assert!(
            std::fs::read_to_string(
                f.host
                    .directory
                    .join("covers")
                    .join(format!("steam_{}.png.meta", shortcut.appid))
            )
            .unwrap()
            .contains("portrait=ok\n")
        );
        let sc_png2 = cover_with(
            &f.host,
            &shortcut,
            &budget,
            stat_user,
            |_| unreachable!("shortcut with portrait=ok must hit fast path"),
            |_| unreachable!(),
            |_, _, _, _| unreachable!(),
            |_, _| unreachable!(),
            |_, _| unreachable!(),
        )
        .unwrap();
        assert_eq!(sc_png2, sc_png);
    }

    #[test]
    fn watch_backs_off_exponentially_on_error_and_resets_when_fingerprint_changes() {
        let start = Instant::now();
        let mut watch = Watch {
            fingerprint: 0,
            synced: None,
            failed: None,
        };
        assert!(watch.is_due(11, start));
        watch.record_err(11, start);
        assert!(!watch.is_due(11, start + Duration::from_secs(29)));
        assert!(watch.is_due(11, start + Duration::from_secs(30)));

        watch.record_err(11, start + Duration::from_secs(30));
        assert!(!watch.is_due(11, start + Duration::from_secs(89)));
        assert!(watch.is_due(11, start + Duration::from_secs(90)));

        // Different fingerprint bypasses backoff immediately.
        assert!(watch.is_due(12, start + Duration::from_secs(31)));

        watch.record_ok(12, start + Duration::from_secs(100));
        assert!(!watch.is_due(12, start + Duration::from_secs(399)));
        assert!(watch.is_due(12, start + Duration::from_secs(400)));
    }
}
