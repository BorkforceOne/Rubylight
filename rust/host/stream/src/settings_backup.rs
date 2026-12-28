//! Settings backup and restore from the console's Troubleshoot page and the
//! tray (docs/configuration.md, "Settings backup and restore"; the archive
//! and its checks are `butterpollo_session::settings_backup`).
//!
//! A restore runs in three steps: `inspect` checks an uploaded archive, keeps
//! it as `backups/pending-<id>.zip` and answers what it changes; `restore`
//! saves the current state, with its secrets, as `backups/before-restore-*`,
//! stages the pending archive and restarts the host; the next start applies
//! it before anything is loaded (`Host::load`).
use crate::state::Shared;
use anyhow::{Context, Result, bail};
use butterpollo_session::settings_backup as core;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const PENDING_PREFIX: &str = "pending-";
/// Before-restore archives kept; older ones are removed.
const KEEP_BEFORE_RESTORE: usize = 5;
/// Minimum age before an abandoned `.inspect-*.tmp` upload is swept by another request.
const INSPECT_TEMP_MAX_AGE: std::time::Duration = std::time::Duration::from_secs(15 * 60);

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn fresh_secret() -> String {
    hex::encode(butterpollo_crypto::crypto::random::<32>())
}

/// Returns true only when a staged backup was applied, or a console message on failure.
/// Also sweeps leftover support bundle zips from previous runs.
pub fn apply_staged(directory: &Path) -> std::result::Result<bool, String> {
    crate::maintenance::sweep_support_bundles_once(directory);
    match core::apply_staged(directory, fresh_secret) {
        Ok(true) => {
            tracing::info!("settings restored from a backup");
            Ok(true)
        }
        Ok(false) => Ok(false),
        Err(error) => {
            tracing::error!(error = %format!("{error:#}"), "the staged settings restore failed");
            Err(restore_warning(&error))
        }
    }
}

fn restore_warning(error: &anyhow::Error) -> String {
    if error.is::<core::CutOff>() {
        return format!(
            "The settings restore was cut off and could not be finished, so some settings are the backup's and some are the earlier ones: {error:#}. To go back, restore the newest backups\\before-restore file."
        );
    }
    if error.is::<core::RollbackFailed>() {
        return format!(
            "The settings restore failed and some changes could not be undone: {error:#}. To go back, restore the newest backups\\before-restore file."
        );
    }
    format!(
        "The settings restore failed and the previous settings were kept: {error:#}. The archive was kept as backups\\restore-failed.zip."
    )
}

/// The archive's file name, with the date and time (UTC).
pub fn file_name(secrets: bool) -> String {
    let now = time::OffsetDateTime::now_utc();
    let stamp = format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    );
    if secrets {
        format!("rubylight-settings-{stamp}-with-secrets.zip")
    } else {
        format!("rubylight-settings-{stamp}.zip")
    }
}

/// Removes a file this export created unless it was committed.
struct TempCleanup(Option<PathBuf>);

impl TempCleanup {
    fn keep(mut self) -> PathBuf {
        self.0.take().expect("the export still owns the file")
    }
}

impl Drop for TempCleanup {
    fn drop(&mut self) {
        if let Some(path) = self.0.take()
            && let Err(error) = std::fs::remove_file(&path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            tracing::warn!(path = %path.display(), %error, "could not remove an abandoned settings backup");
        }
    }
}

/// Only a staged restore gets to keep its snapshot. Finish writing before publishing the name.
fn save_before_restore(directory: &Path, folder: &Path, stamp: u64) -> Result<TempCleanup> {
    let temp = folder.join(format!(".export-{}.tmp", uuid::Uuid::new_v4()));
    let cleanup;
    {
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)?;
        cleanup = TempCleanup(Some(temp.clone()));
        core::export(
            directory,
            true,
            env!("CARGO_PKG_VERSION"),
            now_unix(),
            &mut file,
        )?;
        file.sync_all()?;
    }
    // Restores can share a second. Reserve a newer name exclusively so even the rename
    // that publishes the finished ZIP cannot replace a previous recovery point.
    let stamp = before_restore_files(folder)?
        .last()
        .map_or(stamp, |(latest, _)| stamp.max(latest.saturating_add(1)));
    let before = folder.join(format!("before-restore-{stamp}.zip"));
    std::fs::File::create_new(&before)?;
    let snapshot = TempCleanup(Some(before.clone()));
    std::fs::rename(&temp, before)?;
    cleanup.keep();
    Ok(snapshot)
}

/// The current settings as an archive in memory.
pub fn export(directory: &Path, secrets: bool) -> Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    core::export(
        directory,
        secrets,
        env!("CARGO_PKG_VERSION"),
        now_unix(),
        &mut out,
    )?;
    Ok(out.into_inner())
}

fn backups(directory: &Path) -> PathBuf {
    directory.join(core::BACKUPS)
}

pub fn ensure_backups_dir(directory: &Path) -> Result<PathBuf> {
    let folder = backups(directory);
    if butterpollo_win_io::process::is_system() {
        match std::fs::symlink_metadata(&folder) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                butterpollo_win_io::process::create_folder_administrators_only(&folder)?;
            }
            Err(error) => return Err(error.into()),
            Ok(_) => {}
        }
        butterpollo_win_io::process::restrict_to_administrators(&folder)
            .with_context(|| format!("securing {}", folder.display()))?;
    } else {
        std::fs::create_dir_all(&folder)?;
    }
    Ok(folder)
}

/// The pending archive an `inspect` answered with `token`.
fn pending(directory: &Path, token: &str) -> Result<PathBuf> {
    if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("the restore token is not valid; upload the backup again");
    }
    let path = backups(directory).join(format!("{PENDING_PREFIX}{token}.zip"));
    if !path.is_file() {
        bail!("the uploaded backup is gone; upload it again");
    }
    Ok(path)
}

fn remove_pending(directory: &Path, except: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(backups(directory)) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if Some(path.as_path()) == except {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(PENDING_PREFIX) {
            let _ = std::fs::remove_file(path);
        } else if name.starts_with(".inspect-") && name.ends_with(".tmp") {
            let stale = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age >= INSPECT_TEMP_MAX_AGE);
            if stale {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// Validates a streamed temporary archive on disk without buffering its payload in RAM, promotes
/// it to `backups/pending-<token>.zip`, and returns the restore token and summary.
pub fn inspect_file(directory: &Path, staged_temp: &Path) -> Result<Value> {
    let file = std::fs::File::open(staged_temp).context("the uploaded backup could not be read")?;
    if file.metadata()?.len() > core::MAX_ARCHIVE {
        bail!("the archive is too large");
    }
    let summary = core::inspect_reader(std::io::BufReader::new(file), directory)?;
    let token = hex::encode(butterpollo_crypto::crypto::random::<16>());
    let folder = ensure_backups_dir(directory)?;
    let path = folder.join(format!("{PENDING_PREFIX}{token}.zip"));
    std::fs::rename(staged_temp, &path).context("the uploaded backup could not be kept")?;
    remove_pending(directory, Some(&path));
    Ok(json!({"status": true, "token": token, "summary": summary}))
}

/// Checks an uploaded archive and keeps it for `restore`: the token and what
/// a restore changes.
pub fn inspect(directory: &Path, bytes: &[u8]) -> Result<Value> {
    if bytes.len() as u64 > core::MAX_ARCHIVE {
        bail!("the archive is too large");
    }
    let summary = core::inspect_reader(std::io::Cursor::new(bytes), directory)?;
    let token = hex::encode(butterpollo_crypto::crypto::random::<16>());
    let folder = ensure_backups_dir(directory)?;
    let path = folder.join(format!("{PENDING_PREFIX}{token}.zip"));
    butterpollo_session::state::atomic_write(&path, bytes)?;
    remove_pending(directory, Some(&path));
    Ok(json!({"status": true, "token": token, "summary": summary}))
}

/// Saves the current state, stages the pending archive and asks for a
/// restart. Refused while the host is not idle (stream, launch/stop, app, display, or update).
pub fn restore(h: &Shared, token: &str) -> Result<Value> {
    restore_at(h, token, now_unix())
}

fn restore_at(h: &Shared, token: &str, stamp: u64) -> Result<Value> {
    let _idle = crate::power_action::idle(h).ok_or(Busy)?;
    let directory = &h.directory;
    let path = pending(directory, token)?;
    // The pending file is checked again: it sat on disk since `inspect`.
    core::verify(std::io::BufReader::new(std::fs::File::open(&path)?))
        .context("the uploaded backup can no longer be read")?;
    let folder = ensure_backups_dir(directory)?;
    let snapshot = save_before_restore(directory, &folder, stamp)
        .context("the current settings could not be saved first, so nothing was restored")?;
    std::fs::rename(&path, folder.join(core::STAGED)).context("the backup could not be staged")?;
    let before = snapshot.keep();
    prune_before_restore(directory);
    remove_pending(directory, None);
    tracing::info!(saved = %before.display(), "settings restore staged; restarting");
    h.request_stop("settings_restore_restart", true);
    Ok(
        json!({"status": true, "saved": before.file_name().map(|n| n.to_string_lossy().into_owned())}),
    )
}

fn before_restore_files(folder: &Path) -> std::io::Result<Vec<(u64, PathBuf)>> {
    let mut saved = Vec::new();
    for entry in std::fs::read_dir(folder)? {
        let entry = entry?;
        if let Some(stamp) = entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_prefix("before-restore-")?.strip_suffix(".zip"))
            .and_then(|stamp| stamp.parse::<u64>().ok())
            && entry.file_type()?.is_file()
        {
            saved.push((stamp, entry.path()));
        }
    }
    saved.sort_unstable_by_key(|(stamp, _)| *stamp);
    Ok(saved)
}

fn prune_before_restore(directory: &Path) {
    let Ok(saved) = before_restore_files(&backups(directory)) else {
        return;
    };
    let excess = saved.len().saturating_sub(KEEP_BEFORE_RESTORE);
    for (_, path) in saved.into_iter().take(excess) {
        let _ = std::fs::remove_file(path);
    }
}

/// A restore refused because a device is connected.
#[derive(Debug)]
pub struct Busy;
impl std::fmt::Display for Busy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a device is connected; restore the settings when no device streams")
    }
}
impl std::error::Error for Busy {}

/// The tray's "Back up settings": an archive without secrets in the signed-in
/// user's Documents\Rubylight folder.
pub fn export_from_tray(h: &Shared) -> Result<PathBuf> {
    let environment = butterpollo_win_io::process::user_environment()?;
    let profile = environment
        .get("USERPROFILE")
        .context("the signed-in user's profile folder is unknown")?;
    let target_dir = Path::new(profile).join("Documents").join("Rubylight");
    let path = target_dir.join(file_name(false));
    let staged_folder = ensure_backups_dir(&h.directory)?;
    let staged = staged_folder.join(format!(".tray-export-{}.tmp", uuid::Uuid::new_v4()));
    let _staged_cleanup = TempCleanup(Some(staged.clone()));
    {
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&staged)?;
        core::export(
            &h.directory,
            false,
            env!("CARGO_PKG_VERSION"),
            now_unix(),
            &mut file,
        )?;
        file.sync_all()?;
    }
    let mut source = std::fs::File::open(&staged)?;
    let user_temp = target_dir.join(format!(".rubylight-export-{}.tmp", uuid::Uuid::new_v4()));
    let mut dest =
        butterpollo_win_io::user_folder::as_user(|| -> std::io::Result<std::fs::File> {
            std::fs::create_dir_all(&target_dir)?;
            std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&user_temp)
        })
        .map_err(anyhow::Error::from)??;
    let copy_result = (|| -> std::io::Result<()> {
        std::io::copy(&mut source, &mut dest)?;
        dest.sync_all()?;
        Ok(())
    })();
    drop(dest);
    if let Err(error) = copy_result {
        let _ = butterpollo_win_io::user_folder::as_user(|| std::fs::remove_file(&user_temp));
        return Err(error.into());
    }
    let rename_result =
        butterpollo_win_io::user_folder::as_user(|| std::fs::rename(&user_temp, &path))
            .map_err(anyhow::Error::from)?;
    if let Err(error) = rename_result {
        let _ = butterpollo_win_io::user_folder::as_user(|| std::fs::remove_file(&user_temp));
        return Err(error.into());
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn tempdir() -> Temp {
        let path = std::env::temp_dir().join(format!("rubylight-backup-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        Temp(path)
    }

    #[test]
    fn settings_backup_incomplete_first_rollback_points_to_the_snapshot() {
        let target = tempdir();
        let root = target.path();
        let config = root.join("sunshine.conf");
        let folder = backups(root);
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(
            &config,
            "sunshine_name = Den\nwebhooks = [{\"url\":\"https://example.invalid/a\",\"events\":[\"stream_started\"]}]\n",
        )
        .unwrap();
        std::fs::write(folder.join(core::STAGED), export(root, false).unwrap()).unwrap();
        std::fs::write(&config, "sunshine_name = Study\n").unwrap();
        let before = save_before_restore(root, &folder, 1).unwrap().keep();
        let webhook = butterpollo_session::webhook::secrets_path(root);

        let error = core::apply_staged(root, || {
            // A new webhook asks for a secret after the config changed. Block its write
            // and then the restoration of the earlier config, even when running as root.
            assert!(std::fs::read_to_string(&config).unwrap().contains("Den"));
            std::fs::create_dir_all(&webhook).unwrap();
            std::fs::remove_file(&config).unwrap();
            std::fs::create_dir(&config).unwrap();
            "fresh".to_owned()
        })
        .unwrap_err();
        assert!(error.is::<core::RollbackFailed>());
        assert!(!error.is::<core::CutOff>());
        let warning = restore_warning(&error);
        assert!(warning.contains("webhook_secrets.json"), "{warning}");
        assert!(
            warning.contains("rolling back ") && warning.contains("sunshine.conf"),
            "{warning}"
        );
        assert!(
            warning.contains("some changes could not be undone"),
            "{warning}"
        );
        assert!(warning.contains(r"restore the newest backups\before-restore file"));
        assert!(!warning.contains("previous settings were kept"));
        assert!(folder.join("restore-failed.zip").is_file());
        assert!(!core::apply_staged(root, String::new).unwrap());

        // Once the blocked paths are clear the snapshot named in the notice still works.
        std::fs::remove_dir(&webhook).unwrap();
        std::fs::remove_dir(&config).unwrap();
        std::fs::copy(&before, folder.join(core::STAGED)).unwrap();
        assert!(apply_staged(root).unwrap());
        assert!(std::fs::read_to_string(&config).unwrap().contains("Study"));
    }

    #[test]
    fn settings_backup_inspect_keeps_one_pending_archive_and_restore_needs_its_token() {
        let source = tempdir();
        std::fs::write(source.path().join("sunshine.conf"), "sunshine_name = Den\n").unwrap();
        let bytes = export(source.path(), false).unwrap();

        let target = tempdir();
        let first = inspect(target.path(), &bytes).unwrap();
        let second = inspect(target.path(), &bytes).unwrap();
        let token = second["token"].as_str().unwrap();
        assert_ne!(first["token"], second["token"]);
        assert!(pending(target.path(), first["token"].as_str().unwrap()).is_err());
        assert!(pending(target.path(), token).is_ok());
        assert!(pending(target.path(), "../../sunshine").is_err());
        let changes = second["summary"]["changes"].as_array().unwrap();
        assert!(
            changes.iter().any(|c| c["item"] == "settings"
                && c["detail"].as_str().unwrap().contains("sunshine_name"))
        );
        assert!(inspect(target.path(), b"not a zip").is_err());
    }

    // The next second also changes the width of the timestamp, so names must sort numerically.
    const SNAPSHOT_TIME: u64 = 999_999_999;

    fn blocked_restore() -> (crate::state::test_support::Fixture, String, Vec<u8>) {
        let fixture = crate::state::test_support::Fixture::new();
        let root = &fixture.host.directory;
        let folder = ensure_backups_dir(root).unwrap();
        let config = root.join("sunshine.conf");
        std::fs::write(&config, "sunshine_name = Original\n").unwrap();
        let archive = export(root, true).unwrap();
        let original = folder.join(format!("before-restore-{SNAPSHOT_TIME}.zip"));
        std::fs::write(original, &archive).unwrap();
        std::fs::write(&config, "sunshine_name = Mixed\n").unwrap();
        let upload = inspect(root, &archive).unwrap();
        std::fs::create_dir(folder.join(core::STAGED)).unwrap();
        (
            fixture,
            upload["token"].as_str().unwrap().to_owned(),
            archive,
        )
    }

    #[test]
    fn rejected_restores_do_not_rotate_or_replace_the_recovery_snapshot() {
        let (fixture, token, archive) = blocked_restore();
        let host = &fixture.host;
        let root = &host.directory;
        let folder = backups(root);
        let original = folder.join(format!("before-restore-{SNAPSHOT_TIME}.zip"));
        let advice = r"restore the newest backups\before-restore file";
        crate::host_warnings::notice(root, &host.warnings, "settings_restore", advice);
        std::fs::write(folder.join(".export-other.tmp"), "unrelated").unwrap();
        let entries = || {
            std::fs::read_dir(&folder)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect::<std::collections::BTreeSet<_>>()
        };
        let initial = entries();
        for offset in 1..=KEEP_BEFORE_RESTORE as u64 {
            let error = restore_at(host, &token, SNAPSHOT_TIME + offset).unwrap_err();
            assert!(
                error.to_string().contains("could not be staged"),
                "{error:#}"
            );
            assert_eq!(entries(), initial);
        }
        assert_eq!(std::fs::read(&original).unwrap(), archive);
        assert_eq!(
            std::fs::read(pending(root, &token).unwrap()).unwrap(),
            archive
        );
        assert!(host.stop_reason().is_none());
        assert!(
            crate::host_warnings::visible(root, &host.warnings)
                .iter()
                .any(|w| w.code == "settings_restore" && w.message == advice)
        );
    }

    #[test]
    fn restore_in_the_same_second_keeps_the_first_snapshot_even_on_rejection() {
        let (fixture, token, archive) = blocked_restore();
        let host = &fixture.host;
        let folder = backups(&host.directory);
        let oldest = SNAPSHOT_TIME - (KEEP_BEFORE_RESTORE as u64 - 1);
        for time in oldest..SNAPSHOT_TIME {
            std::fs::write(folder.join(format!("before-restore-{time}.zip")), "old").unwrap();
        }
        let original = folder.join(format!("before-restore-{SNAPSHOT_TIME}.zip"));
        let staged = folder.join(core::STAGED);
        assert!(restore_at(host, &token, SNAPSHOT_TIME).is_err());
        assert_eq!(std::fs::read(&original).unwrap(), archive);
        assert!(folder.join(format!("before-restore-{oldest}.zip")).exists());
        assert!(host.stop_reason().is_none());

        std::fs::remove_dir(&staged).unwrap();
        let answer = restore_at(host, &token, SNAPSHOT_TIME).unwrap();
        let saved = folder.join(answer["saved"].as_str().unwrap());
        assert_eq!(
            saved,
            folder.join(format!("before-restore-{}.zip", SNAPSHOT_TIME + 1))
        );
        assert_eq!(std::fs::read(original).unwrap(), archive);
        assert!(!folder.join(format!("before-restore-{oldest}.zip")).exists());
        assert_eq!(std::fs::read(staged).unwrap(), archive);
        assert!(pending(&host.directory, &token).is_err());
        assert_eq!(host.stop_reason(), Some("settings_restore_restart"));
        assert!(host.restart.load(std::sync::atomic::Ordering::Acquire));

        let snapshot = core::read(std::fs::File::open(saved).unwrap()).unwrap();
        assert!(snapshot.manifest.secrets);
        let target = tempdir();
        core::apply(&snapshot, target.path(), String::new).unwrap();
        assert!(
            std::fs::read_to_string(target.path().join("sunshine.conf"))
                .unwrap()
                .contains("Mixed")
        );
    }

    #[test]
    fn failed_snapshot_reservation_cleans_only_its_own_export() {
        let dir = tempdir();
        let folder = ensure_backups_dir(dir.path()).unwrap();
        let previous = folder.join(format!("before-restore-{}.zip", u64::MAX));
        std::fs::write(&previous, "previous").unwrap();
        let Err(error) = save_before_restore(dir.path(), &folder, u64::MAX) else {
            panic!("a name still in use must not be overwritten");
        };
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::AlreadyExists
        );
        assert_eq!(std::fs::read_to_string(&previous).unwrap(), "previous");
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1);
    }

    #[test]
    fn settings_backup_keeps_the_newest_before_restore_archives() {
        let dir = tempdir();
        let folder = backups(dir.path());
        std::fs::create_dir_all(&folder).unwrap();
        for stamp in 1..=7 {
            std::fs::write(folder.join(format!("before-restore-{stamp}.zip")), "x").unwrap();
        }
        std::fs::write(folder.join(core::STAGED), "x").unwrap();
        prune_before_restore(dir.path());
        let mut left: Vec<String> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "before-restore-3.zip",
                "before-restore-4.zip",
                "before-restore-5.zip",
                "before-restore-6.zip",
                "before-restore-7.zip",
                core::STAGED,
            ]
        );
        assert!(file_name(true).ends_with("-with-secrets.zip"));
        assert!(file_name(false).starts_with("rubylight-settings-"));
    }

    #[test]
    fn restore_refuses_when_host_is_busy_with_transition_app_or_update() {
        let f = crate::state::test_support::Fixture::new();

        {
            let _transition = f.host.launch_transition.lock().unwrap();
            let err = restore(&f.host, "missing-token").unwrap_err();
            assert!(
                err.is::<Busy>(),
                "held launch_transition must refuse: {err}"
            );
        }

        *f.host.current_app.lock().unwrap() = Some(
            crate::process::RunningApp::with_environment(
                &butterpollo_session::state::App::desktop(),
                Default::default(),
            )
            .unwrap(),
        );
        let err = restore(&f.host, "missing-token").unwrap_err();
        assert!(err.is::<Busy>(), "running app must refuse: {err}");
        *f.host.current_app.lock().unwrap() = None;

        *f.host.updates.lock().unwrap() = json!({ "phase": "installing" });
        let err = restore(&f.host, "missing-token").unwrap_err();
        assert!(err.is::<Busy>(), "installing update must refuse: {err}");
    }
}
