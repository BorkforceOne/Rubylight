//! Local launcher discovery. Scanning never starts a launcher or changes its files.
//!
//! Steam and the Epic Games Launcher keep their own records. Heroic keeps those of the Epic and
//! GOG games it installed. Folders of games and ROMs are scanned alongside.
//!
//! The folder scans and Heroic's records are read as on Linux (`rust/linux/io/src/library.rs`).
mod launch;
#[path = "../../../linux/io/src/library/tracking.rs"]
mod tracking;

pub use launch::{game_folder, launch, shared};
pub use tracking::Marker;

use anyhow::{Context, Result};
use butterpollo_session::library::{self, Game, Launch, Source};
use serde::Serialize;
use serde_json::Value;
use std::{
    io::Read,
    path::{Path, PathBuf},
};

#[derive(Serialize)]
pub struct SourceStatus {
    pub source: Source,
    pub name: &'static str,
    pub state: &'static str,
    pub errors: Vec<String>,
    /// Windows named no signed-in user, so the source's games were not read (Microsoft Store
    /// and Xbox, or per-user Epic Games Launcher at the sign-in screen): [`Discovery::skipped`],
    /// not "not installed".
    #[serde(skip)]
    pub signed_out: bool,
}
pub struct Discovery {
    pub sources: Vec<SourceStatus>,
    pub games: Vec<Game>,
}

fn bytes(path: &Path, limit: u64) -> Result<Vec<u8>> {
    use std::os::unix::fs::OpenOptionsExt;
    // Never block the discovery worker opening a pipe in a user-writable folder.
    let file = std::fs::File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .with_context(|| format!("Reading {}", path.display()))?;
    let meta = file.metadata()?;
    anyhow::ensure!(
        meta.is_file() && meta.len() <= limit,
        "Not a launcher file: {}",
        path.display()
    );
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(limit + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() as u64 <= limit,
        "Launcher record is too large: {}",
        path.display()
    );
    Ok(bytes)
}
fn files(folder: &Path, limit: usize, errors: &mut Vec<String>) -> Vec<PathBuf> {
    match std::fs::read_dir(folder) {
        Ok(entries) => entries
            .take(limit)
            .filter_map(|entry| match entry {
                Ok(entry) => Some(folder.join(entry.file_name())),
                Err(error) => {
                    errors.push(format!("Reading {}: {error}", folder.display()));
                    None
                }
            })
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => vec![],
        Err(error) => {
            errors.push(format!("Reading {}: {error}", folder.display()));
            vec![]
        }
    }
}
/// An incomplete catalogue must not prune games omitted by the scan budget.
fn catalogue(folder: &Path, errors: &mut Vec<String>) -> Vec<PathBuf> {
    const LIMIT: usize = 10_000;
    let mut entries = files(folder, LIMIT + 1, errors);
    if entries.len() > LIMIT {
        entries.truncate(LIMIT);
        errors.push(format!(
            "Only the first {LIMIT} entries of {} were read",
            folder.display()
        ));
    }
    entries
}
fn add(result: Result<Option<Game>>, games: &mut Vec<Game>, errors: &mut Vec<String>) {
    match result {
        Ok(Some(mut game)) => {
            let install_dir = Path::new(&game.install_dir);
            if !install_dir.is_dir() {
                return;
            }
            if game.cover.is_none() {
                game.cover = ["cover.png", "cover.jpg", "folder.jpg"]
                    .iter()
                    .map(|file| install_dir.join(file))
                    .find(|file| file.is_file());
            }
            games.push(game);
        }
        Ok(None) => {}
        // With its causes: the outermost context alone names only the record or package.
        Err(error) => errors.push(format!("{error:#}")),
    }
}

/// Whether a file in a game's folder is a program macOS starts.
fn runs(name: &str, metadata: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let library = name.contains(".so.")
        || name.rsplit_once('.').is_some_and(|(_, ext)| {
            ["dylib", "so", "exe", "dll"]
                .iter()
                .any(|skip| ext.eq_ignore_ascii_case(skip))
        });
    metadata.permissions().mode() & 0o100 != 0 && !library
}

/// How many files and folders the scan looks at in one game folder.
const GAME_FOLDER_ENTRIES: usize = 2000;
/// The programs in a game folder and up to two folders below it, the top first, leaving
/// out the folders that never hold the game's own program, and not following links. An
/// application is one program, whatever its folder holds.
/// Whether the scan stopped at [`GAME_FOLDER_ENTRIES`] before it read them all.
fn programs(folder: &Path, errors: &mut Vec<String>) -> (Vec<library::Program>, bool) {
    let mut found = vec![];
    let mut pending = std::collections::VecDeque::from([(PathBuf::new(), 0)]);
    let mut seen = 0;
    while let Some((relative, depth)) = pending.pop_front() {
        for path in files(
            &folder.join(&relative),
            GAME_FOLDER_ENTRIES + 1 - seen,
            errors,
        ) {
            seen += 1;
            if seen > GAME_FOLDER_ENTRIES {
                return (found, true);
            }
            let (Some(name), Ok(metadata)) = (path.file_name(), std::fs::symlink_metadata(&path))
            else {
                continue;
            };
            let lower = name.to_string_lossy().to_lowercase();
            let relative = relative.join(name);
            if metadata.is_dir() && lower.ends_with(".app") {
                if let Some(program) = crate::process::bundle_program(&path) {
                    found.push(library::Program {
                        path: relative,
                        size: std::fs::metadata(program).map_or(0, |program| program.len()),
                    });
                }
            } else if metadata.is_dir() {
                if depth < 2 && !library::LOCAL_SKIPPED_FOLDERS.contains(&lower.as_str()) {
                    pending.push_back((relative, depth + 1));
                }
            } else if metadata.is_file() && runs(&lower, &metadata) {
                found.push(library::Program {
                    path: relative,
                    size: metadata.len(),
                });
            }
        }
    }
    (found, false)
}

/// Why a configured game folder cannot be read, if it cannot.
fn unreadable_root(root: &Path) -> Option<String> {
    let shown = root.display();
    if !root.is_absolute() {
        return Some(format!("The game folder {shown} is not a full path."));
    }
    if root.is_dir() {
        return None;
    }
    if root.exists() {
        return Some(format!("The game folder {shown} is a file, not a folder."));
    }
    Some(format!("The game folder {shown} does not exist."))
}
/// Folders a folder of games holds that are not games.
fn hidden_folder(folder: &Path) -> bool {
    folder
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with(['$', '.']))
}

/// Maximum filesystem entries inspected for a single ROM profile before stopping.
const ROM_PROFILE_ENTRIES: usize = 10_000;
/// Maximum subdirectory nesting scanned when a ROM profile enables recursive scanning.
const ROM_MAX_DEPTH: usize = 6;
/// Maximum per-profile skip warnings emitted into `butterpollo.log` so unreadable trees do not spam.
const ROM_SKIP_WARN_LIMIT: usize = 20;

/// Result of inspecting a single filesystem entry during a ROM folder scan.
#[derive(Debug, PartialEq, Eq)]
enum RomEntryKind {
    /// Regular file, or a symlink/reparse point resolving to a regular file.
    File,
    /// Regular directory (never a symlink) that may be recursed into.
    Directory,
    /// Symlink or junction resolving to a directory (never recursed into).
    LinkedDirectory,
    /// Non-file, non-directory entry (or an unrelated symlink/reparse point).
    Other,
}

/// Classifies a ROM folder entry from its `symlink_metadata` flags, resolving file symlinks
/// via `follow` while never turning symlinked directories into recursable [`RomEntryKind::Directory`].
fn classify_rom_entry<F>(
    is_symlink: bool,
    is_dir: bool,
    is_file: bool,
    matches_extension: bool,
    follow: F,
) -> std::io::Result<RomEntryKind>
where
    F: FnOnce() -> std::io::Result<(bool, bool)>,
{
    if is_symlink {
        if !matches_extension {
            return Ok(RomEntryKind::Other);
        }
        let (target_is_file, target_is_dir) = follow()?;
        return Ok(if target_is_file {
            RomEntryKind::File
        } else if target_is_dir {
            RomEntryKind::LinkedDirectory
        } else {
            RomEntryKind::Other
        });
    }
    if is_dir {
        return Ok(RomEntryKind::Directory);
    }
    if is_file {
        return Ok(RomEntryKind::File);
    }
    if !matches_extension {
        return Ok(RomEntryKind::Other);
    }
    let (target_is_file, target_is_dir) = follow()?;
    Ok(if target_is_file {
        RomEntryKind::File
    } else if target_is_dir {
        RomEntryKind::LinkedDirectory
    } else {
        RomEntryKind::Other
    })
}

fn warn_rom_skip(
    warnings: &mut usize,
    profile: &str,
    path: &Path,
    error: Option<&std::io::Error>,
    message: &'static str,
) {
    *warnings = warnings.saturating_add(1);
    if *warnings <= ROM_SKIP_WARN_LIMIT {
        if let Some(error) = error {
            tracing::warn!(profile, path = %path.display(), %error, "{message}");
        } else {
            tracing::warn!(profile, path = %path.display(), "{message}");
        }
    }
}

/// Per-ROM sidecar cover next to a ROM file (`<stem>.{png,jpg,jpeg}`), or
/// `cover.{png,jpg,jpeg}` / `folder.{png,jpg,jpeg}` when the ROM sits inside a
/// dedicated subfolder below `rom_root` (never inheriting from the shared root).
fn rom_sidecar_cover(rom_path: &Path, rom_root: &Path) -> Option<PathBuf> {
    let parent = rom_path.parent()?;
    let stem = rom_path.file_stem()?.to_string_lossy();
    if let Some(exact) = ["png", "jpg", "jpeg"]
        .into_iter()
        .map(|ext| parent.join(format!("{stem}.{ext}")))
        .find(|candidate| candidate.is_file())
    {
        return Some(exact);
    }
    let in_subfolder = library::folder_key(&parent.to_string_lossy())
        != library::folder_key(&rom_root.to_string_lossy());
    if !in_subfolder {
        return None;
    }
    [
        "cover.png",
        "cover.jpg",
        "cover.jpeg",
        "folder.png",
        "folder.jpg",
        "folder.jpeg",
    ]
    .into_iter()
    .map(|name| parent.join(name))
    .find(|candidate| candidate.is_file())
}

/// Scans configured emulator ROM-folder profiles for matching ROM files, following file symlinks
/// while never recursing into directory symlinks.
fn roms(settings: &library::Settings, games: &mut Vec<Game>, errors: &mut Vec<String>) {
    for profile in &settings.rom_profiles {
        if let Some(error) = unreadable_root(&profile.rom_dir) {
            errors.push(format!("{}: {error}", profile.name));
            continue;
        }
        let emulator_available = profile.emulator.is_absolute()
            && (crate::process::bundle_program(&profile.emulator).is_some()
                || profile
                    .emulator
                    .to_str()
                    .and_then(crate::process::find_program)
                    .is_some());
        if !emulator_available {
            errors.push(format!(
                "{}: Emulator executable was not found: {}",
                profile.name,
                profile.emulator.display()
            ));
        }
        let mut pending = std::collections::VecDeque::from([(profile.rom_dir.clone(), 0usize)]);
        let mut seen = 0usize;
        let mut skipped_warnings = 0usize;
        let mut cut_short = false;
        let mut unread = false;
        while let Some((dir, depth)) = pending.pop_front() {
            for path in files(&dir, ROM_PROFILE_ENTRIES + 1 - seen, errors) {
                seen += 1;
                if seen > ROM_PROFILE_ENTRIES {
                    cut_short = true;
                    break;
                }
                let metadata = match std::fs::symlink_metadata(&path) {
                    Ok(metadata) => metadata,
                    Err(error) => {
                        unread |= error.kind() != std::io::ErrorKind::NotFound;
                        warn_rom_skip(
                            &mut skipped_warnings,
                            &profile.name,
                            &path,
                            Some(&error),
                            "skipping unreadable entry during ROM folder scan",
                        );
                        continue;
                    }
                };
                let matches_ext = profile.matches_extension(&path);
                let kind = match classify_rom_entry(
                    metadata.file_type().is_symlink(),
                    metadata.is_dir(),
                    metadata.is_file(),
                    matches_ext,
                    || {
                        let target = std::fs::metadata(&path)?;
                        Ok((target.is_file(), target.is_dir()))
                    },
                ) {
                    Ok(kind) => kind,
                    Err(error) => {
                        // A link to nothing is a game that is gone, anything else was not read.
                        unread |= error.kind() != std::io::ErrorKind::NotFound;
                        warn_rom_skip(
                            &mut skipped_warnings,
                            &profile.name,
                            &path,
                            Some(&error),
                            "skipping broken or unreadable ROM symlink",
                        );
                        continue;
                    }
                };
                match kind {
                    RomEntryKind::File if matches_ext => {
                        if let Some(mut game) =
                            library::rom_game(profile, &path, emulator_available)
                        {
                            game.cover = rom_sidecar_cover(&path, &profile.rom_dir);
                            games.push(game);
                        }
                    }
                    RomEntryKind::File => {}
                    RomEntryKind::Directory => {
                        if matches_ext {
                            warn_rom_skip(
                                &mut skipped_warnings,
                                &profile.name,
                                &path,
                                None,
                                "skipping directory matching ROM extension (split ROM folder is a directory, not a single file)",
                            );
                        }
                        if profile.recursive && depth < ROM_MAX_DEPTH && !hidden_folder(&path) {
                            pending.push_back((path, depth + 1));
                        }
                    }
                    RomEntryKind::LinkedDirectory => {
                        warn_rom_skip(
                            &mut skipped_warnings,
                            &profile.name,
                            &path,
                            None,
                            "skipping symlink or junction matching ROM extension that points to a directory",
                        );
                    }
                    RomEntryKind::Other if matches_ext => {
                        warn_rom_skip(
                            &mut skipped_warnings,
                            &profile.name,
                            &path,
                            None,
                            "skipping ROM entry whose target is not a regular file",
                        );
                    }
                    RomEntryKind::Other => {}
                }
            }
            if cut_short {
                break;
            }
        }
        if skipped_warnings > ROM_SKIP_WARN_LIMIT {
            tracing::warn!(
                profile = %profile.name,
                folder = %profile.rom_dir.display(),
                suppressed = skipped_warnings - ROM_SKIP_WARN_LIMIT,
                "suppressed additional ROM folder scan warnings"
            );
        }
        if cut_short {
            errors.push(format!(
                "{}: Only the first {ROM_PROFILE_ENTRIES} entries of {} were read",
                profile.name,
                profile.rom_dir.display()
            ));
        }
        if unread {
            errors.push(format!(
                "{}: Some entries of {} could not be read",
                profile.name,
                profile.rom_dir.display()
            ));
        }
    }
}

/// An application right in a folder of games, which is how most come on macOS.
fn application(folder: &Path) -> Option<Game> {
    let mut game = Game::new(
        Source::Local,
        library::folder_key(&folder.to_string_lossy()),
        folder.file_stem()?.to_string_lossy().trim().to_owned(),
        folder,
        Some(Launch::Program {
            program: folder.to_str()?.to_owned(),
            arguments: String::new(),
        }),
    );
    game.working_dir = folder.parent()?.into();
    Some(game)
}

/// One game per subfolder of the configured game folders. A folder that is missing is an
/// error of its own; the other folders are still read.
fn local(settings: &library::Settings, games: &mut Vec<Game>, errors: &mut Vec<String>) {
    for root in &settings.local_folders {
        if let Some(error) = unreadable_root(root) {
            errors.push(error);
            continue;
        }
        for folder in catalogue(root, errors) {
            if !folder.is_dir() || hidden_folder(&folder) || settings.excluded(&folder) {
                continue;
            }
            if crate::process::bundle_program(&folder).is_some() {
                add(Ok(application(&folder)), games, errors);
                continue;
            }
            let (found, cut_short) = programs(&folder, errors);
            let game = library::local(&folder, &found);
            if cut_short {
                if game.is_none() {
                    errors.push(format!(
                        "No game program is among the first {GAME_FOLDER_ENTRIES} files in {}.",
                        folder.display()
                    ));
                } else {
                    // The top folders came first, so the program found is the top one.
                    tracing::debug!(folder = %folder.display(), "the game folder scan read only its first {GAME_FOLDER_ENTRIES} files");
                }
            }
            add(Ok(game), games, errors);
        }
    }
}

impl Discovery {
    /// The sources the scan did not read: turned off in the settings, or not readable while no
    /// user is signed in ([`Self::signed_out`]).
    pub fn skipped(&self) -> impl Iterator<Item = Source> + '_ {
        self.sources
            .iter()
            .filter(|status| status.state == "disabled" || status.signed_out)
            .map(|status| status.source)
    }
    /// The sources not read because Windows named no signed-in user: their games keep the state
    /// an earlier scan found (`Scan::carrying`).
    pub fn signed_out(&self) -> impl Iterator<Item = Source> + '_ {
        self.sources
            .iter()
            .filter(|status| status.signed_out)
            .map(|status| status.source)
    }
}

/// Runs `work` at the lowest CPU and disk priority, so reading a library's files never competes
/// with a running stream. Hold no lock in it.
pub fn in_background<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        let thread = scope.spawn(|| {
            // The work gets a thread of its own, which stays this low.
            // SAFETY: takes plain numbers and only changes this thread.
            unsafe {
                libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_BACKGROUND, 0);
            }
            work()
        });
        thread
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

fn steam(include_shortcuts: bool, games: &mut Vec<Game>, errors: &mut Vec<String>) -> bool {
    let roots = crate::steam::roots();
    let discovery = butterpollo_session::steam::discover_checked_with(&roots, include_shortcuts);
    for game in discovery.games {
        if !butterpollo_session::steam::importable(&game, false) {
            continue;
        }
        let mut entry = Game::new(
            Source::Steam,
            game.appid.to_string(),
            game.name.clone(),
            Path::new(&game.install_dir),
            Some(Launch::Uri {
                uri: butterpollo_session::steam::launch_uri(&game),
            }),
        );
        entry.cover = game.artwork().map(Path::to_path_buf);
        add(Ok(Some(entry)), games, errors);
    }
    !roots.is_empty()
}

/// Heroic's settings folder.
fn heroic() -> Option<PathBuf> {
    let folder = crate::user_folder::application_support()?.join("heroic");
    folder.is_dir().then_some(folder)
}
/// The games of Epic's own launcher, from its records below `data`.
fn epic_launcher(data: &Path, games: &mut Vec<Game>, errors: &mut Vec<String>) {
    for path in files(&data.join("Manifests"), 10_000, errors) {
        if path.extension().is_some_and(|kind| kind == "item") {
            let game = bytes(&path, 16 * 1024 * 1024)
                .and_then(|record| library::epic(&record))
                .with_context(|| format!("Reading {}", path.display()));
            add(game, games, errors);
        }
    }
}
fn json(path: &Path) -> Result<Option<Value>> {
    // Only a file that is not there means no games; one that cannot be looked at is an error.
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => {}
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("Reading {}", path.display())),
    }
    serde_json::from_slice(&bytes(path, 16 * 1024 * 1024)?)
        .map(Some)
        .with_context(|| format!("Reading {}", path.display()))
}
/// The titles and square covers Heroic keeps of a store's library, by the store's game id.
fn titles(path: &Path) -> std::collections::BTreeMap<String, (String, Option<String>)> {
    let library = json(path).ok().flatten().unwrap_or_default();
    let games = library["library"]
        .as_array()
        .or_else(|| library["games"].as_array());
    games
        .into_iter()
        .flatten()
        .filter_map(|game| {
            let cover = game["art_square"]
                .as_str()
                .filter(|url| url.starts_with("https://"));
            Some((
                game["app_name"].as_str()?.to_owned(),
                (game["title"].as_str()?.to_owned(), cover.map(str::to_owned)),
            ))
        })
        .collect()
}
fn heroic_game(
    source: Source,
    runner: &str,
    id: &str,
    title: Option<&str>,
    folder: &str,
    known: &std::collections::BTreeMap<String, (String, Option<String>)>,
) -> Option<Game> {
    let safe = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    if id.is_empty() || !id.chars().all(safe) {
        return None;
    }
    let known = known.get(id);
    let title = title.or_else(|| known.map(|(title, _)| title.as_str()))?;
    let mut game = Game::new(
        source,
        id.to_owned(),
        title.to_owned(),
        Path::new(folder),
        Some(Launch::Uri {
            uri: format!("heroic://launch/{runner}/{id}"),
        }),
    );
    game.cover_url = known.and_then(|(_, cover)| cover.clone());
    Some(game)
}
fn epic(folder: &Path) -> Result<Vec<Game>> {
    let installed = folder.join("legendaryConfig/legendary/installed.json");
    let Some(installed) = json(&installed)? else {
        return Ok(vec![]);
    };
    let known = titles(&folder.join("store_cache/legendary_library.json"));
    Ok(installed
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, game)| game["is_dlc"] != true)
        .filter_map(|(id, game)| {
            let folder = game["install_path"].as_str()?;
            heroic_game(
                Source::Epic,
                "legendary",
                id,
                game["title"].as_str(),
                folder,
                &known,
            )
        })
        .collect())
}
fn gog(folder: &Path) -> Result<Vec<Game>> {
    let Some(installed) = json(&folder.join("gog_store/installed.json"))? else {
        return Ok(vec![]);
    };
    let known = titles(&folder.join("store_cache/gog_library.json"));
    Ok(installed["installed"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|game| game["is_dlc"] != true)
        .filter_map(|game| {
            let (id, folder) = (game["appName"].as_str()?, game["install_path"].as_str()?);
            heroic_game(Source::Gog, "gog", id, None, folder, &known)
        })
        .collect())
}

pub fn discover(settings: &library::Settings) -> Discovery {
    let mut sources = vec![];
    let mut games = vec![];
    let heroic = heroic();
    let epic_data = crate::user_folder::application_support()
        .map(|folder| folder.join("Epic/EpicGamesLauncher/Data"))
        .filter(|folder| folder.is_dir());
    for source in Source::ALL {
        let mut status = SourceStatus {
            source,
            name: source.name(),
            state: "disabled",
            errors: vec![],
            signed_out: false,
        };
        if !settings.enabled(source) {
            sources.push(status);
            continue;
        }
        let errors = &mut status.errors;
        let available = match source {
            Source::Steam => steam(settings.steam_include_shortcuts, &mut games, errors),
            Source::Epic | Source::Gog => {
                if let Some(folder) = &heroic {
                    let found = if source == Source::Epic {
                        epic(folder)
                    } else {
                        gog(folder)
                    };
                    match found {
                        Ok(found) => {
                            for game in found {
                                add(Ok(Some(game)), &mut games, errors);
                            }
                        }
                        Err(error) => errors.push(format!("{error:#}")),
                    }
                }
                let own = epic_data.as_ref().filter(|_| source == Source::Epic);
                if let Some(data) = own {
                    epic_launcher(data, &mut games, errors);
                }
                heroic.is_some() || own.is_some()
            }
            Source::Local => {
                local(settings, &mut games, errors);
                true
            }
            Source::Rom => {
                roms(settings, &mut games, errors);
                true
            }
            // These launchers are Windows programs, or keep no records here that are read yet.
            Source::Battlenet | Source::Ea | Source::Ubisoft | Source::Microsoft => false,
        };
        if !errors.is_empty() {
            // One launcher's trouble never hides the others: its games found so far stay.
            tracing::warn!(
                source = source.key(),
                ?errors,
                "the launcher scan is incomplete"
            );
        }
        status.state = if !status.errors.is_empty() {
            "error"
        } else if available {
            "available"
        } else {
            "unavailable"
        };
        sources.push(status);
    }
    Discovery {
        sources,
        games: library::finish(games),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal application whose program is `program`.
    fn bundle(path: &Path, program: &str) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path.join("Contents/MacOS")).unwrap();
        std::fs::write(
            path.join("Contents/Info.plist"),
            format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>CFBundleExecutable</key><string>{program}</string></dict></plist>"),
        )
        .unwrap();
        let program = path.join("Contents/MacOS").join(program);
        std::fs::write(&program, "#!/bin/sh\nexit 7\n").unwrap();
        std::fs::set_permissions(program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn what_cannot_be_read_is_an_error_not_an_empty_library() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("roms");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("Game.rom"), b"rom").unwrap();
        std::fs::write(folder.join("installed.json"), b"{}").unwrap();
        let mode = |mode| {
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap()
        };
        // Listed, but nothing in it can be looked at.
        mode(0o400);
        if std::fs::metadata(folder.join("Game.rom")).is_ok() {
            // Root reads it all the same.
            mode(0o700);
            return;
        }
        let settings = library::Settings {
            rom_profiles: vec![library::RomProfile {
                id: "any".into(),
                name: "Any".into(),
                emulator: "/usr/bin/true".into(),
                args: "{rom}".into(),
                rom_dir: folder.clone(),
                extensions: vec![".rom".into()],
                recursive: false,
            }],
            ..Default::default()
        };
        let (mut games, mut errors) = (vec![], vec![]);
        roms(&settings, &mut games, &mut errors);
        let list = json(&folder.join("installed.json"));
        mode(0o700);
        assert!(games.is_empty());
        assert!(
            errors
                .iter()
                .any(|error| error.contains("could not be read")),
            "{errors:?}"
        );
        assert!(list.is_err());
    }

    #[test]
    fn an_application_is_one_game_and_starts_its_program() {
        let root = tempfile::tempdir().unwrap();
        bundle(&root.path().join("Orbit.app"), "orbit");
        bundle(&root.path().join("Comet/Uninstall.app"), "gone");
        bundle(&root.path().join("Comet/Comet Deluxe.app"), "comet");
        std::fs::create_dir(root.path().join("Saves")).unwrap();
        let settings = library::Settings {
            local_folders: vec![root.path().to_owned()],
            ..library::Settings::default()
        };
        let (mut games, mut errors) = (vec![], vec![]);
        local(&settings, &mut games, &mut errors);
        games.sort_by(|a, b| a.name.cmp(&b.name));
        assert!(errors.is_empty(), "{errors:?}");
        let names: Vec<_> = games.iter().map(|game| game.name.as_str()).collect();
        assert_eq!(names, ["Comet", "Orbit"]);
        for game in &games {
            let action = game.launch.as_ref().unwrap();
            assert!(!shared(action));
            let process = launch(action, None, false, &Default::default())
                .unwrap()
                .unwrap();
            let code = process.wait(std::time::Duration::from_secs(10)).unwrap();
            assert_eq!(code, 7);
        }
    }

    #[test]
    fn heroic_lists_epic_and_gog_games() {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(
            "legendaryConfig/legendary/installed.json",
            r#"{"Abc":{"title":"One","install_path":"/g/One","is_dlc":false},"D":{"title":"DLC","install_path":"/g/One","is_dlc":true}}"#,
        );
        write(
            "gog_store/installed.json",
            r#"{"installed":[{"appName":"12","install_path":"/g/Two"}]}"#,
        );
        write(
            "store_cache/gog_library.json",
            r#"{"games":[{"app_name":"12","title":"Two","art_square":"https://x/y.jpg"}]}"#,
        );
        let epic = epic(dir.path()).unwrap();
        assert_eq!((epic.len(), epic[0].name.as_str()), (1, "One"));
        let gog = gog(dir.path()).unwrap();
        assert_eq!(gog[0].name, "Two");
        assert_eq!(gog[0].cover_url.as_deref(), Some("https://x/y.jpg"));
    }

    #[test]
    fn the_epic_launchers_records_are_read_below_its_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("Three");
        std::fs::create_dir_all(dir.path().join("Manifests")).unwrap();
        std::fs::create_dir(&game).unwrap();
        let record = serde_json::json!({"AppName": "Abc", "CatalogNamespace": "ns",
            "CatalogItemId": "item", "DisplayName": "Three", "InstallLocation": game,
            "LaunchExecutable": "Three.app/Contents/MacOS/Three"});
        std::fs::write(dir.path().join("Manifests/1.item"), record.to_string()).unwrap();
        let (mut games, mut errors) = (vec![], vec![]);
        epic_launcher(dir.path(), &mut games, &mut errors);
        assert_eq!((games.len(), errors.len()), (1, 0));
        assert_eq!(games[0].name, "Three");
    }
}
