//! The frame limiter. On Linux and Windows it holds a game back from inside or through its driver;
//! nothing of the kind exists here yet, so games run free and the console says so.
use anyhow::Result;
use butterpollo_config::config::Config;
use butterpollo_media_policy::framegen::{
    LimiterMode, Policy, Rate, driver_cap::Held, limiter_mode,
};
use serde_json::{Value as Json, json};
use std::path::Path;

const MISSING: &str =
    "Limiting a game's frame rate isn't available on macOS yet. Limit it in the game itself.";

pub fn take_stale_nvidia(_directory: &Path) -> Option<String> {
    None
}
/// No host sets a cap here, so none can have been left behind.
pub fn recover(_directory: &Path) -> Result<()> {
    Ok(())
}
pub fn publish(_directory: &Path) -> Result<()> {
    anyhow::bail!(MISSING)
}
pub fn provider_usable(_config: &Config) -> bool {
    false
}
pub fn warn_automatic_cap_needs_rtss_once(_config: &Config) {}
pub fn driver_usable() -> bool {
    false
}
pub fn settle_driver(_limit: std::time::Duration) {}
/// What holds the games of a stream with `policy`, for the console.
pub fn held(policy: &Policy) -> Held {
    Held::none(if policy.enabled || policy.uncapped {
        "not_available"
    } else {
        ""
    })
}
/// Only a cap the user asked for is missed.
pub fn current_warning(policy: &Policy, explicit: bool) -> Option<String> {
    (explicit && policy.enabled).then(|| MISSING.to_owned())
}
/// A stream's share in the limiter, which holds nothing.
pub struct Lease;
impl Lease {
    pub fn warning(&self, policy: &Policy, explicit: bool) -> Option<String> {
        current_warning(policy, explicit)
    }
    pub fn acquire(_directory: &Path, _config: &Config, _policy: &Policy) -> Result<Self> {
        Ok(Self)
    }
}
pub fn can_retarget() -> bool {
    false
}
pub fn retarget_rate(_config: &Config, _policy: &Policy, on_done: impl FnOnce() + Send + 'static) {
    on_done();
}
pub fn steer(_rate: Rate) {}
pub fn active_rate() -> Option<Rate> {
    None
}
pub fn game_environment<'a>(_own: impl Iterator<Item = &'a String>) -> Vec<(&'static str, String)> {
    Vec::new()
}
pub fn status(config: &Config) -> Json {
    let on = limiter_mode(config) != LimiterMode::Off;
    json!({"status":true,"enabled":on,"configured_provider":if on {"auto"} else {"none"},
        "active_provider":"none","rtss_available":false,"configured_path":"","path_configured":false,
        "resolved_path":"","path_exists":false,"hooks_found":false,"rtss_version":null,
        "profile_found":false,"can_bootstrap_profile":false,"process_running":false,
        "message":MISSING})
}
pub fn follow_display(_display: Option<Rate>) {}
pub fn following() -> bool {
    false
}
pub fn queue_clamping() -> bool {
    false
}
pub fn pending_sign_in() -> bool {
    false
}
pub fn display_read_due(window_due: bool, following: bool) -> bool {
    window_due || following
}
pub fn follow_queue_clamp(
    _rendered_fps_milli: u32,
    _gpu_busy_percent: Option<u8>,
    _card_full: bool,
) {
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInApply {
    Idle,
    Finished,
}
pub fn try_apply_pending_sign_in() -> SignInApply {
    SignInApply::Idle
}
