//! Host-level orchestration for the One-Click USB/IP Repair Doctor console endpoints.
//!
//! Serializes repairs behind `power_action::idle` so a driver restart or reinstall can
//! never disrupt an active stream, launch, teardown, or forwarded USB attachment.

use crate::state::Shared;
use anyhow::{Result, bail};
#[cfg(windows)]
use butterpollo_session::usbip_doctor::diagnose;
use butterpollo_session::usbip_doctor::{Diagnosis, RepairOutcome};
#[cfg(any(target_os = "linux", target_os = "macos"))]
use butterpollo_win_io::usbip_doctor::diagnose;
use serde_json::{Value, json};
use std::path::PathBuf;

fn install_dir(h: &Shared) -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| h.assets.parent().unwrap_or(&h.assets).to_path_buf())
}

/// Whether this is the installed service's host, which alone may limit the driver.
fn installed(h: &Shared) -> bool {
    butterpollo_win_io::service::is_installed_host(&h.directory)
}

fn active_counts(h: &Shared) -> (usize, usize) {
    let streams = h.sessions.lock().unwrap().active.len();
    let usb = h.usb.list().len();
    (streams, usb)
}

/// Inspect the USB/IP controller health and return a plain-language [`Diagnosis`].
pub fn status(h: &Shared) -> Diagnosis {
    let enabled = h.config.read().unwrap().usb_forwarding();
    let (streams, usb) = active_counts(h);
    let probe = butterpollo_win_io::usbip_doctor::inspect(&install_dir(h), enabled, streams, usb);
    diagnose(&probe)
}

/// As the host starts, before any stream: the installed service's host limits a driver Rubylight
/// installed. The log says how that went and which devices the driver attaches by itself.
#[cfg(windows)]
pub fn check_driver(h: &Shared) {
    use butterpollo_win_io::usbip_doctor::{log_saved_devices, settle_access};
    settle_access(installed(h));
    log_saved_devices();
}

/// Format [`status`] as a console API JSON response (`GET /api/usb/doctor`).
pub fn status_json(h: &Shared) -> Result<Value> {
    let diag = status(h);
    Ok(json!({
        "status": true,
        "diagnosis": diag,
    }))
}

/// Run the safe one-click USB/IP repair flow (`POST /api/usb/doctor/repair`).
pub fn repair(h: &Shared) -> Result<Value> {
    let Some(_idle_gate) = crate::power_action::idle(h) else {
        bail!("End active streams and quit the running app before repairing the USB/IP driver.");
    };
    if !h.usb.list().is_empty() {
        bail!("Detach forwarded USB devices before repairing the USB/IP driver.");
    }
    let dir = install_dir(h);
    let before = status(h);
    if let Some(reason) = before.repair_blocked_reason.as_deref() {
        bail!("{reason}");
    }
    let outcome: RepairOutcome =
        butterpollo_win_io::usbip_doctor::repair(&dir, &before, installed(h))?;
    h.usb.invalidate_driver_cache();
    let after = status(h);
    Ok(json!({
        "status": true,
        "outcome": outcome,
        "diagnosis": after,
    }))
}
