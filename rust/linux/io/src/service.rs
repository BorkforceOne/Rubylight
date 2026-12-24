//! The service the host runs as: a systemd user unit.
use std::path::Path;
pub const NAME: &str = "rubylight.service";

/// Separate profiles must never take over the desktop's limiter, credentials or port file.
pub fn default_profile(profile: &Path) -> bool {
    let installed = butterpollo_session::paths::installed_profile();
    profile == installed
        || profile
            .canonicalize()
            .ok()
            .zip(installed.canonicalize().ok())
            .is_some_and(|(active, installed)| active == installed)
}

/// Both installation layouts use the same share and systemd directories.
pub fn installation_prefix(package: &Path) -> Option<&Path> {
    if package.ends_with("lib/rubylight") {
        package.parent()?.parent()
    } else {
        package.ends_with("bin").then(|| package.parent()).flatten()
    }
}

pub fn installed_in(package: &Path) -> bool {
    installation_prefix(package).is_some_and(|prefix| {
        prefix.join("lib/systemd/user/rubylight.service").is_file()
            && prefix
                .join("share/rubylight/assets/web/index.html")
                .is_file()
    })
}

pub fn is_installed_host(profile: &Path) -> bool {
    default_profile(profile)
        && std::env::current_exe().is_ok_and(|program| program.parent().is_some_and(installed_in))
}

/// A locally built distribution package has no updater command the host can promise.
pub fn package_manager(
    _installed: bool,
) -> Option<butterpollo_session::installed_by::PackageManager> {
    None
}
pub fn name() -> &'static str {
    NAME
}
/// The exit code with which the host asks systemd to start it again at once
/// (`RestartForceExitStatus=75` in the unit).
pub const RESTART_EXIT_CODE: u32 = 75;
/// The exit code of a host that shut down with its login session.
pub const SESSION_ENDED_EXIT_CODE: u32 = 0;
/// Nucleus Co-op runs on Windows only, so no session of it can have left settings behind.
pub fn restore_nucleus_layers(_config: &std::path::Path) -> bool {
    true
}
