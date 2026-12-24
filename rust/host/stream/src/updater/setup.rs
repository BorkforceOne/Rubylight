//! Updates on Windows: the installed service starts the release's setup, which replaces the host.
use super::{
    check_recovery, failed, installing_record, remove_download, report_failed_install,
    setup_failure,
};
use crate::state::Shared;
use anyhow::{Context, Result};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock, PoisonError},
};

/// Why this copy has no in-app updates.
pub(super) const UNSUPPORTED: &str = "Install Rubylight as a Windows service to use in-app updates";

pub(super) fn supported(h: &Shared) -> bool {
    static IS_SYSTEM: OnceLock<bool> = OnceLock::new();
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, bool>>> = OnceLock::new();
    if !*IS_SYSTEM.get_or_init(butterpollo_win_io::process::is_system) {
        return false;
    }
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(&supported) = cache
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&h.directory)
    {
        return supported;
    }
    let profile = butterpollo_session::paths::installed_profile();
    let supported = std::fs::canonicalize(&h.directory)
        .ok()
        .zip(std::fs::canonicalize(profile).ok())
        .is_some_and(|(a, b)| a == b);
    let mut guard = cache.lock().unwrap_or_else(PoisonError::into_inner);
    if guard.len() >= 64 {
        guard.clear();
    }
    guard.insert(h.directory.clone(), supported);
    supported
}

/// The package manager that installed this copy, and its command. The host's own updates work beside
/// winget's and Chocolatey's, which go by the version Windows lists.
pub(super) fn installed_by(h: &Shared) -> Option<(&'static str, &'static str)> {
    butterpollo_win_io::service::package_manager(supported(h))
        .map(|manager| (manager.name(), manager.update_command()))
}

/// The folder this host runs from, which setup installed and secured.
pub(super) fn download_folder(_h: &Shared) -> Result<PathBuf> {
    Ok(std::env::current_exe()?
        .parent()
        .context("installation folder missing")?
        .to_path_buf())
}

/// Starts the downloaded setup, which stops this host and starts the new one.
pub(super) fn start(h: &Shared, package: &Path, version: &str, install_now: bool) -> Result<()> {
    let install = download_folder(h)?;
    // A persistent attempt record also prevents automatic retry loops.
    let before = check_recovery(&h.directory)?;
    let update_lock = open_update_lock(&h.directory)?;
    let download = package.parent().map(Path::to_path_buf);
    let mut command = std::process::Command::new(package);
    use butterpollo_win_io::os::process::CommandExt;
    // The installer must survive the service stopping its host job.
    command
        .creation_flags(0x01000000 | 0x08000000)
        .args(["--quiet", "--update"])
        .args(install_now.then_some("--end-streams"))
        .arg("--install-dir")
        .arg(&install)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = command.spawn().context("starting the update installer")?;
    let setup_pid = child.id();
    let setup_started = butterpollo_win_io::process::creation_time(setup_pid);
    let setup = (setup_started != 0).then_some((setup_pid, setup_started));
    if let Err(error) = butterpollo_session::state::write_json(
        &h.directory.join("update-result.json"),
        &installing_record(version, &install, setup, &before),
    ) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    drop(update_lock);
    let h = h.clone();
    std::thread::spawn(move || {
        let result = child.wait();
        // If the old host is still here, setup failed before the restart.
        // It has exited, so its folder can go.
        if let Some(download) = &download {
            remove_download(download);
        }
        let error = setup_failure(&h.directory, result);
        let reason = format!("{error:#}");
        failed(&mut h.updates.lock().unwrap(), error);
        report_failed_install(&h, Some(reason));
    });
    Ok(())
}

/// Hold `update.lock` across spawning setup and recording its identity in
/// `update-result.json` so setup cannot race ahead of the write and service
/// recovery cannot mark the update failed while setup is still starting. Setup's
/// `open_lock` retries `ERROR_SHARING_VIOLATION` briefly until this handle drops.
fn open_update_lock(profile: &Path) -> Result<std::fs::File> {
    use butterpollo_win_io::os::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .share_mode(0)
        .open(profile.join("update.lock"))
        .context("Another update is already running")
}
