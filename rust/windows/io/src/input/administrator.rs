//! What a host without administrator rights, such as a portable one, says about the virtual input
//! driver and the USB driver. They open for the Rubylight service and for administrators; without
//! them keyboard and mouse use `SendInput`, and there are no virtual controllers.

use super::{gamepad_backend::VHF_INTERFACE, gamepads::interface_present, open_interface};
use butterpollo_win_pnp::usb_driver;
use windows::{
    Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED},
    core::GUID,
};

/// The controller warning on a stream, and why a launch that waits for its controllers failed.
pub(super) const CONTROLLERS: &str = "Virtual controllers need administrator rights, which this Rubylight was started without. Start Rubylight as administrator to use them. Keyboard and mouse remain available.";
/// The mouse warning on a stream whose Mouse driver mode asks for the virtual mouse.
pub(super) const MOUSE: &str = "Mouse input uses Windows injection instead of the virtual mouse, which needs administrator rights. Start Rubylight as administrator to use it, or set Mouse driver mode to Windows injection.";

/// Whether one of the drivers is on this PC and this host needs administrator rights to use it.
/// The installed host has them. Nothing stays open.
pub fn administrator_needed() -> bool {
    !has_rights()
        && [VHF_INTERFACE, usb_driver::INTERFACE]
            .into_iter()
            .any(refused)
}

/// Records the access list setup gives the virtual gamepad device, if one runs with another. For the
/// installed service's host. It applies once the device starts again, so nothing in use is touched.
pub fn limit_gamepad() {
    use butterpollo_win_pnp::device_access::{
        GAMEPAD_ACCESS, instance_ids, others, record, record_each, running_lists,
    };
    let limited = running_lists(&VHF_INTERFACE).is_ok_and(|lists| {
        lists
            .iter()
            .all(|list| others(list, GAMEPAD_ACCESS).is_none())
    });
    if limited {
        return;
    }
    let recorded = instance_ids(&VHF_INTERFACE).and_then(|devices| {
        let (_, failed) = record_each(devices, |device| record(device, GAMEPAD_ACCESS));
        failed.map_or(Ok(()), Err)
    });
    match recorded {
        Ok(()) => tracing::info!(
            "who may open the virtual gamepad device is limited once Windows restarts"
        ),
        Err(error) => tracing::warn!(
            error = %format!("{error:#}"),
            "who may open the virtual gamepad device could not be limited"
        ),
    }
}

fn refused(interface: GUID) -> bool {
    if !interface_present(interface) {
        return false;
    }
    match open_interface(interface) {
        Ok(handle) => {
            // SAFETY: the handle was just opened here and is closed once.
            let _ = unsafe { CloseHandle(handle) };
            false
        }
        Err(error) => needs_rights(&error, false),
    }
}

/// Whether `error`, from opening the input driver, means that this host needs administrator rights.
pub(super) fn explains(error: &anyhow::Error) -> bool {
    needs_rights(error, has_rights())
}

/// A host that has the rights, or can't tell, is never told to start with them.
fn has_rights() -> bool {
    crate::process::elevated().unwrap_or(true)
}

fn needs_rights(error: &anyhow::Error, has_rights: bool) -> bool {
    !has_rights
        && error.chain().any(|cause| {
            cause
                .downcast_ref::<windows::core::Error>()
                .is_some_and(|error| error.code() == ERROR_ACCESS_DENIED.to_hresult())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};

    fn opening(code: WIN32_ERROR) -> anyhow::Error {
        anyhow::Error::new(windows::core::Error::from_hresult(code.to_hresult()))
            .context("opening the virtual input driver")
    }

    #[test]
    fn only_a_host_without_administrator_rights_is_told_to_start_with_them() {
        assert!(needs_rights(&opening(ERROR_ACCESS_DENIED), false));
        assert!(!needs_rights(&opening(ERROR_ACCESS_DENIED), true));
        assert!(!needs_rights(&opening(ERROR_FILE_NOT_FOUND), false));
        assert!(!needs_rights(&anyhow::anyhow!("no such device"), false));
    }

    #[test]
    fn each_text_says_how_to_get_the_device_back() {
        for text in [CONTROLLERS, MOUSE] {
            assert!(text.contains("Start Rubylight as administrator"), "{text}");
        }
        assert!(CONTROLLERS.contains("Keyboard and mouse remain available"));
    }
}
