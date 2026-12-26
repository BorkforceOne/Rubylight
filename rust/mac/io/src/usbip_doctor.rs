//! USB/IP diagnostics for a host without a virtual USB controller.
use anyhow::{Result, bail};
use butterpollo_session::usbip_doctor::{
    Diagnosis, Finding, HealthStatus, RepairOutcome, Severity, UsbipProbe,
};
use std::path::Path;
const UNAVAILABLE: &str = "USB/IP attachment isn't available on macOS yet";
pub fn inspect(
    _install_dir: &Path,
    usb_forwarding_enabled: bool,
    active_streams: usize,
    active_usb_attachments: usize,
) -> UsbipProbe {
    UsbipProbe {
        usb_forwarding_enabled,
        expected_version: String::new(),
        active_streams,
        active_usb_attachments,
        ..Default::default()
    }
}
pub fn diagnose(probe: &UsbipProbe) -> Diagnosis {
    Diagnosis {
        status: HealthStatus::NotInstalled,
        summary: UNAVAILABLE.into(),
        can_repair: false,
        repair_blocked_reason: Some(UNAVAILABLE.into()),
        findings: vec![Finding {
            code: "macos_unavailable".into(),
            severity: Severity::Warning,
            title: "USB/IP is unavailable".into(),
            detail: UNAVAILABLE.into(),
            fixable: false,
        }],
        plan: Default::default(),
        probe: probe.clone(),
    }
}
pub fn repair(
    _install_dir: &Path,
    _diagnosis: &Diagnosis,
    _installed: bool,
) -> Result<RepairOutcome> {
    bail!(UNAVAILABLE)
}
