//! Linux exposes controller devices to the active seat. No privileged installer runs in the host.
use crate::state::Shared;
use serde_json::{Value, json};

pub const BROKEN: &str = "gamepad_driver_broken";
pub const WAITS: &str = "gamepad_driver_waits";

fn problem(h: &Shared) -> Option<String> {
    let pad = {
        let config = h.config.read().unwrap();
        if !config.boolean("controller", true) {
            return None;
        }
        config.get("gamepad", "auto").to_owned()
    };
    butterpollo_win_io::input::check_controller(&pad)
        .err()
        .map(|e| e.to_string())
}

pub fn look(h: &Shared) {
    // The setup reminder belongs to the installed host. Private profiles
    // can still ask for the exact controller status through the console.
    if !butterpollo_win_io::service::is_installed_host(&h.directory) {
        return;
    }
    match problem(h) {
        Some(message) => h.warnings.set(WAITS, &message),
        None => h.warnings.clear(WAITS),
    }
}

pub fn status(h: &Shared) -> Value {
    let reason = problem(h);
    json!({"status": true, "works": reason.is_none(), "repairing": false, "last": null, "problem": reason})
}

pub fn repair(h: &Shared) -> Result<(), String> {
    Err(problem(h).unwrap_or_else(|| "No controller setup is required.".into()))
}
