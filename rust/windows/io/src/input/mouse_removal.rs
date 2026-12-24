//! PCs that go down once a mouse is removed, because of another program's driver (#362): what
//! Automatic would plug in with a mouse in it stays out there, and the stream says so.

use butterpollo_input_policy::input_policy::Policy;
use butterpollo_session::session::Warnings;
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

/// Windows' class of mice. A filter named here sits on every mouse.
const MOUSE_CLASS: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4D36E96F-E325-11CE-BFC1-08002BE10318}";

const FIRMWARE: &str = r"HARDWARE\DESCRIPTION\System\BIOS";

/// One text whatever was left out, under one code, so a stream says it once.
const WARNING: &str = "VirtualBox Guest Additions on this PC crash Windows when a virtual mouse is removed. On Automatic, Rubylight therefore plugs in no virtual mouse, touchpad or Steam controller. Uninstall Oracle VirtualBox Guest Additions in Windows and restart the PC.";

fn mouse_filters() -> Vec<String> {
    crate::usbip_doctor::read_multi_sz(MOUSE_CLASS, "UpperFilters").unwrap_or_default()
}

/// The name the firmware gives this PC.
fn product() -> Option<String> {
    crate::steam::registry_string(HKEY_LOCAL_MACHINE, FIRMWARE, "SystemProductName")
}

/// Whether a driver on this PC takes it down once a mouse is removed.
pub(super) fn breaks_this_pc() -> bool {
    #[cfg(test)]
    return tests::BREAKS.get();
    #[cfg(not(test))]
    butterpollo_input_policy::virtual_devices_end::breaks_mouse_removal(
        &mouse_filters(),
        product().as_deref(),
    )
}

pub(super) fn warn(warnings: &Warnings) {
    warnings.set("mouse_removal_crashes", WARNING);
}

/// `policy` as this PC can carry it out.
pub(super) fn for_this_pc(mut policy: Policy) -> Policy {
    if breaks_this_pc() {
        policy.leave_out_mice();
    }
    policy
}

/// [`for_this_pc`] for a stream's mouse, with a word on what it goes without.
pub(super) fn for_this_pc_reported(mut policy: Policy, warnings: &Warnings) -> Policy {
    if breaks_this_pc() && policy.leave_out_mice() {
        tracing::warn!(
            mode = ?policy.mouse_mode,
            "what Automatic would plug in with a mouse in it stays out: VBoxMouse.sys of VirtualBox Guest Additions crashes this PC once one is removed"
        );
        warn(warnings);
    }
    policy
}

#[cfg(test)]
pub(super) mod tests;
