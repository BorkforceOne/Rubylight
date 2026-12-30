//! What macOS lets the host do, and asking for it.
//!
//! The checks never show a prompt. The requests do, at most once per program and only because
//! somebody is starting a stream; after that macOS leaves the choice to System Settings.
use objc2_core_graphics::{
    CGPreflightPostEventAccess, CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess,
};
use std::sync::Once;

/// macOS answers a running program with what held when it started, hence the restart.
pub const SCREEN_RECORDING: &str = "Rubylight may not record this Mac's screen. Allow it in System Settings, Privacy & Security, Screen & System Audio Recording, then restart Rubylight";
pub const ACCESSIBILITY: &str = "Rubylight may not control this Mac. Allow it in System Settings, Privacy & Security, Accessibility";

pub fn screen_recording() -> bool {
    CGPreflightScreenCaptureAccess()
}
pub fn post_events() -> bool {
    CGPreflightPostEventAccess()
}
/// Screen access blocks capture. Input is optional even if the player leaves it enabled.
pub fn missing() -> Option<&'static str> {
    (!screen_recording()).then_some(SCREEN_RECORDING)
}

pub fn needs_input(config: &butterpollo_config::config::Config) -> bool {
    config.boolean("keyboard", true) || config.boolean("mouse", true)
}

/// Only command-line builds ask at stream start. The menu app asks from a local button.
pub fn request_screen_recording() {
    static ASKED: Once = Once::new();
    if crate::tray::bundled() {
        crate::tray::notify("Rubylight", SCREEN_RECORDING);
        return;
    }
    ASKED.call_once(|| {
        if let Err(error) = std::thread::Builder::new()
            .name("rubylight-ask-screen".into())
            .spawn(|| CGRequestScreenCaptureAccess())
        {
            tracing::warn!(%error, "macOS could not be asked for a permission");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use butterpollo_config::config::Config;
    #[test]
    fn controllers_alone_do_not_require_accessibility() {
        let config = Config::parse("keyboard=false\nmouse=false\ncontroller=true").unwrap();
        assert!(!needs_input(&config));
        assert!(needs_input(&Config::default()));
    }
}
