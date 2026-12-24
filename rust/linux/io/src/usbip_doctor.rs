//! Linux imports USB devices directly into the virtual host controller.
//! Report the same access the controller will use, without changing permissions.
use crate::input::UsbipDriver;
use anyhow::{Result, bail};
use butterpollo_session::usbip_doctor::{
    Diagnosis, Finding, HealthStatus, RepairOutcome, Severity, UsbipProbe,
};
use std::path::Path;

pub fn inspect(
    _install_dir: &Path,
    usb_forwarding_enabled: bool,
    active_streams: usize,
    active_usb_attachments: usize,
) -> UsbipProbe {
    UsbipProbe {
        usb_forwarding_enabled,
        client_exe_present: UsbipDriver::find().is_some(),
        expected_version: String::new(),
        installed_version: Path::new("/sys/devices/platform/vhci_hcd.0")
            .exists()
            .then(|| {
                std::fs::read_to_string("/proc/sys/kernel/osrelease")
                    .unwrap_or_default()
                    .trim()
                    .to_owned()
            }),
        active_streams,
        active_usb_attachments,
        ..Default::default()
    }
}

pub fn diagnose(probe: &UsbipProbe) -> Diagnosis {
    let (status, code, title, detail) = if probe.client_exe_present {
        (
            HealthStatus::Healthy,
            "healthy",
            "USB/IP is ready",
            "The host can attach devices to the Linux virtual USB controller.",
        )
    } else if probe.installed_version.is_some() {
        (
            HealthStatus::NeedsRepair,
            "vhci_access",
            "USB/IP access is restricted",
            "The host needs read access to the controller status and write access to its attach interface. Ask the administrator to grant access only to trusted users.",
        )
    } else {
        (
            HealthStatus::NotInstalled,
            "vhci_missing",
            "USB/IP is unavailable",
            "The virtual USB controller is missing. Ask the administrator to install and load the vhci_hcd kernel module.",
        )
    };
    Diagnosis {
        status,
        summary: title.to_owned(),
        can_repair: false,
        repair_blocked_reason: None,
        findings: vec![Finding {
            code: code.to_owned(),
            severity: if status == HealthStatus::Healthy {
                Severity::Ok
            } else {
                Severity::Warning
            },
            title: title.to_owned(),
            detail: detail.to_owned(),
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
    bail!(
        "USB/IP kernel modules and their access permissions are managed by the system administrator"
    )
}
