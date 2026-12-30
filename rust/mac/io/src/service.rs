//! What would start the host with the login: a launchd agent, which Rubylight doesn't set up yet.
//! So no copy of the host counts as an installed one.
use std::path::Path;

/// The label a launchd agent of Rubylight would have.
pub const NAME: &str = "rubylight";
/// The exit code with which the host asks whoever started it to start it again.
pub const RESTART_EXIT_CODE: u32 = 75;
/// The exit code of a host that shut down with its login session.
pub const SESSION_ENDED_EXIT_CODE: u32 = 0;

/// Separate profiles must never take over the default one's credentials or port file.
pub fn default_profile(profile: &Path) -> bool {
    let installed = butterpollo_session::paths::installed_profile();
    profile == installed
        || profile
            .canonicalize()
            .ok()
            .zip(installed.canonicalize().ok())
            .is_some_and(|(active, installed)| active == installed)
}
pub fn installation_prefix(_package: &Path) -> Option<&Path> {
    None
}
pub fn installed_in(_package: &Path) -> bool {
    false
}
pub fn is_installed_host(_profile: &Path) -> bool {
    false
}
pub fn name() -> &'static str {
    NAME
}
/// Nucleus Co-op runs on Windows only, so no session of it can have left settings behind.
pub fn restore_nucleus_layers(_config: &Path) -> bool {
    true
}
