//! The setup log in %TEMP%, kept for support whether setup succeeds or not. An elevated setup
//! also leaves a copy with the host's logs ([`keep`]), where the console's support bundle finds
//! it: the %TEMP% of an update the service started is one that nobody looks in.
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
    /// This run's copy is already with the host's logs.
    kept: bool,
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
                kept: false,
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
        kept: false,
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
/// administrators can change. Called again, it brings the copy up to date.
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
        let logs = profile.join("logs");
        match std::fs::create_dir(&logs) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(error.into());
            }
            _ => {}
        }
        crate::system::trusted_dir_only(&logs)?;
        let mut log = LOG.lock().unwrap();
        let Some(log) = log.as_mut() else {
            return Ok(());
        };
        store(&mut log.file, &logs, !log.kept)?;
        log.kept = true;
        Ok(())
    })();
    if let Err(error) = kept {
        line(format!(
            "note: the setup log was not copied to the host's logs: {error:#}"
        ));
    }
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
        let elapsed = log.started.elapsed().as_secs_f64();
        for line in text.as_ref().lines() {
            let _ = writeln!(log.file, "[{elapsed:8.3}] {line}");
        }
        let _ = log.file.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
