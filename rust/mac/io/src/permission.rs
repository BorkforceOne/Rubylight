//! What macOS lets the host do, and asking for it.
//!
//! The checks never show a prompt. The requests do, at most once per program and only because
//! somebody is starting a stream; after that macOS leaves the choice to System Settings.
use objc2_core_graphics::{
    CGPreflightPostEventAccess, CGPreflightScreenCaptureAccess, CGRequestPostEventAccess,
    CGRequestScreenCaptureAccess,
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
/// What a stream still needs from the person at this Mac. Never shows a prompt.
pub fn missing() -> Option<&'static str> {
    if !screen_recording() {
        Some(SCREEN_RECORDING)
    } else if !post_events() {
        Some(ACCESSIBILITY)
    } else {
        None
    }
}
pub fn request_screen_recording() {
    static ASKED: Once = Once::new();
    ask(
        "rubylight-ask-screen",
        || CGRequestScreenCaptureAccess(),
        &ASKED,
    );
}
pub fn request_post_events() {
    static ASKED: Once = Once::new();
    ask(
        "rubylight-ask-control",
        || CGRequestPostEventAccess(),
        &ASKED,
    );
}
/// Off the caller's thread: a launch must not wait for somebody to answer on the Mac.
fn ask(name: &str, request: fn() -> bool, asked: &'static Once) {
    // A remote stream must never raise a dialog on an unattended Mac.
    // The menu app requests both permissions from a local button instead.
    if crate::tray::bundled() {
        return;
    }
    asked.call_once(|| {
        if let Err(error) = std::thread::Builder::new().name(name.into()).spawn(request) {
            tracing::warn!(%error, "macOS could not be asked for a permission");
        }
    });
}
