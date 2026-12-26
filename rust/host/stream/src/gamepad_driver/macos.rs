//! Controller driver status on macOS.

use crate::state::Shared;
use serde_json::{Value, json};

pub const BROKEN: &str = "gamepad_driver_broken";
pub const WAITS: &str = "gamepad_driver_waits";
const UNAVAILABLE: &str = "Virtual controllers aren't available on macOS yet.";

pub fn look(_: &Shared) {}

pub fn status(_: &Shared) -> Value {
    json!({"status": true, "works": false, "repairing": false, "last": null, "problem": UNAVAILABLE})
}

pub fn repair(_: &Shared) -> Result<(), String> {
    Err(UNAVAILABLE.into())
}
