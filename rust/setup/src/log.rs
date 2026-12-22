//! The setup log in %TEMP%, kept for support whether setup succeeds or not. An elevated setup
//! also writes a copy with the host's logs ([`keep`]), where the console's support bundle finds
//! it: the %TEMP% of an update the service started is one that nobody looks in. The copy grows
//! with the log, so it also has what a setup did that crashed or lost power. The logs an earlier
//! run left in %TEMP% are never read back: other programs can change them.
use anyhow::{Context, Result};
use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

struct Log {
    path: PathBuf,
    file: std::fs::File,
    started: Instant,
    /// This run's copy with the host's logs, once there is one. Only administrators can change
    /// the folder it is in.
    kept: Option<PathBuf>,
    /// This run holds the setup-wide lock ([`only_setup`]).
    only_setup: bool,
}
impl Log {
    fn write(&mut self, text: &str) {
        let elapsed = self.started.elapsed().as_secs_f64();
        let mut lines = String::new();
        for line in text.lines() {
            lines.push_str(&format!("[{elapsed:8.3}] {line}\n"));
        }
        let _ = self.file.write_all(lines.as_bytes());
        let _ = self.file.flush();
        // Opened by name each time: an open file would keep setup from moving the profile aside.
        // Never created here, so a profile that is gone stays gone.
        if let Some(kept) = &self.kept
            && let Ok(mut copy) = std::fs::OpenOptions::new().append(true).open(kept)
        {
            let _ = copy.write_all(lines.as_bytes());
            // A step or a command that is about to run may be the one that stops Windows.
            if text.starts_with("== ") || text.starts_with("> ") {
                let _ = copy.sync_data();
            }
        }
    }
    fn forget_copy(&mut self) {
        self.kept = None;
    }
}
static LOG: Mutex<Option<Log>> = Mutex::new(None);

/// Open `%TEMP%\butterpollo-setup-<unix time>-<pid>-<nonce>.log` exclusively
/// (`create_new`) so a pre-created file or symlink in a shared temp directory
/// is never truncated or followed.
pub fn open() -> Option<PathBuf> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let seconds = now.as_secs();
    let nanos = now.subsec_nanos();
    let pid = std::process::id();
    let temp = std::env::temp_dir();
    for attempt in 0u32..16 {
        let path = temp.join(format!(
            "butterpollo-setup-{seconds}-{pid}-{nanos:09x}-{attempt}.log"
        ));
        if let Ok(file) = std::fs::OpenOptions::new()
            .create_new(true)
            // `keep` reads it back through this handle, never by its name.
            .read(true)
            .write(true)
            .open(&path)
        {
            *LOG.lock().unwrap() = Some(Log {
                path: path.clone(),
                file,
                started: Instant::now(),
                kept: None,
                only_setup: false,
            });
            line(format!(
                "Rubylight setup {} (unix time {seconds})",
                env!("CARGO_PKG_VERSION")
            ));
            return Some(path);
        }
    }
    None
}
/// Open the log at `path`, after what it holds if `append`.
pub fn open_at(path: PathBuf, append: bool) -> Option<PathBuf> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    if let Some(folder) = path.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(append)
        .truncate(!append)
        .open(&path)
        .ok()?;
    *LOG.lock().unwrap() = Some(Log {
        path: path.clone(),
        file,
        started: Instant::now(),
        kept: None,
        only_setup: false,
    });
    line(format!(
        "Rubylight setup {} (unix time {seconds})",
        env!("CARGO_PKG_VERSION")
    ));
    Some(path)
}
/// The copy's name in the profile's `logs`; the run before it is `setup.log.1`. The host's
/// support bundle names both.
const KEPT: &str = "setup.log";
/// The most of the log that is copied: its end.
const KEPT_TAIL: u64 = 8 * 1024 * 1024;

/// Copy this run's log to `<profile>\logs\setup.log`, only into folders that nobody but
/// administrators can change. From then on each line goes there too; called again, it brings
/// the copy up to date.
pub fn keep(profile: &Path) {
    let kept = (|| -> Result<()> {
        let root = profile.parent().context("profile has no parent")?;
        // Nothing is installed: there is no console to hand the log out.
        if !profile.is_dir() {
            return Ok(());
        }
        crate::system::trusted_parents(root)?;
        crate::system::trusted_dir_only(root)?;
        crate::system::trusted_dir_only(profile)?;
        // An empty profile takes another host's settings; a `logs` folder in it would not let it.
        if std::fs::read_dir(profile)?.next().is_none() {
            return Ok(());
        }
        let logs = profile.join("logs");
        match std::fs::create_dir(&logs) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(error.into());
            }
            _ => {}
        }
        crate::system::trusted_dir_only(&logs)?;
        copy_to(&logs)?;
        // What a first installation that failed left there.
        for name in [KEPT.to_owned(), format!("{KEPT}.1")] {
            let _ = std::fs::remove_file(root.join(name));
        }
        Ok(())
    })();
    if let Err(error) = kept {
        line(format!(
            "note: the setup log was not copied to the host's logs: {error:#}"
        ));
    }
}
/// Copy the log into `folder`, which only administrators can change.
fn copy_to(folder: &Path) -> Result<()> {
    let mut log = LOG.lock().unwrap();
    let Some(log) = log.as_mut() else {
        return Ok(());
    };
    let target = folder.join(KEPT);
    store(
        &mut log.file,
        folder,
        log.kept.as_deref() != Some(target.as_path()),
    )?;
    log.kept = Some(target);
    Ok(())
}
/// Stop writing to the copy until [`keep`] has checked its folder again. Before the settings root is
/// moved aside: until setup makes it anew, any user can put a folder of theirs in its place, and
/// the copy is opened by name.
pub fn forget_copy() {
    if let Some(log) = LOG.lock().unwrap().as_mut() {
        log.forget_copy();
    }
}
/// This run holds the setup-wide lock: its copy replaces no other running setup's.
pub fn only_setup() {
    if let Some(log) = LOG.lock().unwrap().as_mut() {
        log.only_setup = true;
    }
}
/// A copy of this run's log that every user of this PC may read, for a desktop whose user can't
/// open the administrator's %TEMP%: the one with the host's logs, or before there is a profile,
/// `setup.log` in the settings root, which setup creates here as an installation would.
pub fn readable_copy(profile: &Path) -> Option<PathBuf> {
    {
        let log = LOG.lock().unwrap();
        let log = log.as_ref()?;
        // A driver repair logs there itself.
        if log.path.starts_with(profile) {
            return Some(log.path.clone());
        }
        if !log.only_setup {
            return None;
        }
    }
    keep(profile);
    let kept = || {
        let log = LOG.lock().unwrap();
        log.as_ref()?.kept.clone().filter(|kept| kept.is_file())
    };
    if let Some(kept) = kept() {
        return Some(kept);
    }
    let copied = (|| -> Result<()> {
        let root = profile.parent().context("profile has no parent")?;
        crate::system::trusted_parents(root)?;
        if std::fs::symlink_metadata(root)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        {
            crate::system::create_restricted(root, true)?;
        }
        crate::system::trusted_dir_only(root)?;
        copy_to(root)
    })();
    if let Err(error) = copied {
        line(format!(
            "note: the setup log was not copied for other users: {error:#}"
        ));
        return None;
    }
    kept()
}
/// Write the end of `source` to `setup.log` in `logs`, keeping the previous one if `rotate`.
/// Both are put in place by renaming, which never writes through a link. `source` is left at
/// its end, where the log goes on.
fn store(source: &mut std::fs::File, logs: &Path, rotate: bool) -> Result<()> {
    let target = logs.join(KEPT);
    let temporary = logs.join(format!("{KEPT}.{}.tmp", std::process::id()));
    let written = (|| -> Result<()> {
        let length = source.seek(SeekFrom::End(0))?;
        source.seek(SeekFrom::Start(length.saturating_sub(KEPT_TAIL)))?;
        let _ = std::fs::remove_file(&temporary);
        let mut copy = std::fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temporary)?;
        std::io::copy(&mut Read::by_ref(source).take(KEPT_TAIL), &mut copy)?;
        copy.sync_all()?;
        drop(copy);
        if rotate {
            match std::fs::rename(&target, logs.join(format!("{KEPT}.1"))) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(error.into());
                }
                _ => {}
            }
        }
        std::fs::rename(&temporary, &target)?;
        Ok(())
    })();
    source.seek(SeekFrom::End(0))?;
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    written
}
pub fn path() -> Option<PathBuf> {
    LOG.lock().unwrap().as_ref().map(|log| log.path.clone())
}
pub fn line(text: impl AsRef<str>) {
    if let Some(log) = LOG.lock().unwrap().as_mut() {
        log.write(text.as_ref());
    }
}
/// Log a crash of setup itself, from its panic hook: never waits for the log, which the thread
/// that crashed may hold.
pub fn crashed(what: &str) {
    if let Ok(mut log) = LOG.try_lock()
        && let Some(log) = log.as_mut()
    {
        log.write(&format!("setup crashed: {what}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copy_has_what_a_setup_did_that_never_ended() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let logs = temp.path().join("logs");
        std::fs::create_dir(&logs)?;
        let path = temp.path().join("temp.log");
        let mut log = Log {
            file: std::fs::OpenOptions::new()
                .create_new(true)
                .read(true)
                .write(true)
                .open(&path)?,
            path: path.clone(),
            started: Instant::now(),
            kept: None,
            only_setup: true,
        };
        log.write("== Preparing");
        store(&mut log.file, &logs, true)?;
        log.kept = Some(logs.join(KEPT));
        // No later `keep`: Windows stops here.
        log.write("== Setting up the display driver\n> pnputil /add-driver");
        let copy = std::fs::read_to_string(logs.join(KEPT))?;
        assert!(copy.contains("== Preparing"), "{copy}");
        assert!(copy.contains("] > pnputil /add-driver\n"), "{copy}");
        assert_eq!(copy, std::fs::read_to_string(&path)?);
        // Setup moves or removes a profile: the log goes on, and nothing is made there again.
        std::fs::remove_dir_all(&logs)?;
        log.write("== Copying files");
        assert!(!logs.exists());
        assert!(std::fs::read_to_string(&path)?.contains("== Copying files"));
        Ok(())
    }

    #[test]
    fn a_forgotten_copy_is_not_written_through_a_folder_put_in_its_place() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let logs = temp.path().join("logs");
        std::fs::create_dir(&logs)?;
        let path = temp.path().join("temp.log");
        let mut log = Log {
            file: std::fs::OpenOptions::new()
                .create_new(true)
                .read(true)
                .write(true)
                .open(&path)?,
            path: path.clone(),
            started: Instant::now(),
            kept: None,
            only_setup: true,
        };
        store(&mut log.file, &logs, true)?;
        log.kept = Some(logs.join(KEPT));
        // Setup moves the profile aside, and another account's folder takes its place.
        log.forget_copy();
        std::fs::rename(&logs, temp.path().join("aside"))?;
        std::fs::create_dir(&logs)?;
        std::fs::write(logs.join(KEPT), "somebody else's")?;
        log.write("error: the profile could not be made");
        assert_eq!(std::fs::read_to_string(logs.join(KEPT))?, "somebody else's");
        assert!(std::fs::read_to_string(&path)?.contains("could not be made"));
        // The move itself does so first.
        let profile = include_str!("install/profile.rs");
        let forgets = profile.find("crate::log::forget_copy();").unwrap();
        assert!(forgets < profile.find("std::fs::rename(root, &aside)").unwrap());
        Ok(())
    }

    #[test]
    fn the_hosts_logs_keep_this_run_and_the_one_before() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let logs = temp.path().join("logs");
        std::fs::create_dir(&logs)?;
        let run = |name: &str| {
            std::fs::OpenOptions::new()
                .create_new(true)
                .read(true)
                .write(true)
                .open(temp.path().join(name))
        };
        let read = |name: &str| std::fs::read_to_string(logs.join(name));
        let mut failed = run("first")?;
        writeln!(failed, "error: the update failed")?;
        store(&mut failed, &logs, true)?;
        assert_eq!(read("setup.log")?, "error: the update failed\n");
        assert!(read("setup.log.1").is_err());
        // The same run again: its later lines follow, and nothing is rotated.
        writeln!(failed, "exit code 1")?;
        store(&mut failed, &logs, false)?;
        assert_eq!(
            read("setup.log")?,
            "error: the update failed\nexit code 1\n"
        );
        assert!(read("setup.log.1").is_err());
        // The next run leaves the failed one readable.
        let mut second = run("second")?;
        writeln!(second, "exit code 0")?;
        store(&mut second, &logs, true)?;
        assert_eq!(read("setup.log")?, "exit code 0\n");
        assert!(read("setup.log.1")?.contains("the update failed"));
        assert_eq!(std::fs::read_dir(&logs)?.count(), 2, "no temporary file");
        Ok(())
    }
}
