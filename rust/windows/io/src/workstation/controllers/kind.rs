//! Which HID devices a game could read as a controller. A mouse, a keyboard or
//! a headset's buttons that come and go at the PC are none of its business.

use windows::{
    Win32::{
        Devices::{
            DeviceAndDriverInstallation::{
                CM_Get_DevNode_PropertyW, CM_Get_Device_Interface_PropertyW,
                CM_LOCATE_DEVNODE_PHANTOM, CM_Locate_DevNodeW, CONFIGRET, CR_SUCCESS,
            },
            Properties::{
                DEVPKEY_Device_HardwareIds, DEVPKEY_Device_InstanceId, DEVPROP_TYPE_STRING,
                DEVPROP_TYPE_STRING_LIST, DEVPROPTYPE,
            },
        },
        Foundation::DEVPROPKEY,
    },
    core::PCWSTR,
};

/// Generic Desktop joystick, game pad and multi-axis controller.
pub(super) fn is_controller(page: u16, usage: u16) -> bool {
    page == 1 && matches!(usage, 4 | 5 | 8)
}

/// Whether the device behind a HID interface's terminated name is one of them.
/// It may be gone again. One that says nothing about itself counts as one.
pub(super) fn may_be_controller(name: &[u16]) -> bool {
    counts(hardware_ids(name).as_deref())
}

fn counts(ids: Option<&[u16]>) -> bool {
    let found = ids.map_or_else(Vec::new, usages);
    found.is_empty() || (found.iter()).any(|(page, usage)| is_controller(*page, *usage))
}

fn hardware_ids(name: &[u16]) -> Option<Vec<u16>> {
    if name.last() != Some(&0) {
        return None;
    }
    let instance = property(DEVPROP_TYPE_STRING, |kind, value, len| {
        // SAFETY: the name is terminated and `value` provides `len` bytes.
        unsafe {
            CM_Get_Device_Interface_PropertyW(
                PCWSTR(name.as_ptr()),
                &DEVPKEY_Device_InstanceId,
                kind,
                Some(value),
                len,
                0,
            )
        }
    })?;
    let mut node = 0;
    // SAFETY: `property` ends every text with a zero, and `node` receives the answer.
    let found = unsafe {
        CM_Locate_DevNodeW(
            &mut node,
            PCWSTR(instance.as_ptr()),
            CM_LOCATE_DEVNODE_PHANTOM,
        )
    };
    if found != CR_SUCCESS {
        return None;
    }
    const IDS: &DEVPROPKEY = &DEVPKEY_Device_HardwareIds;
    property(DEVPROP_TYPE_STRING_LIST, |kind, value, len| {
        // SAFETY: `value` provides `len` bytes for a node Windows just named.
        unsafe { CM_Get_DevNode_PropertyW(node, IDS, kind, Some(value), len, 0) }
    })
}

/// A text or a list of them, with the zero at its end.
fn property(
    expected: DEVPROPTYPE,
    ask: impl FnOnce(&mut DEVPROPTYPE, *mut u8, &mut u32) -> CONFIGRET,
) -> Option<Vec<u16>> {
    let mut value = vec![0u16; 2048];
    let mut kind = DEVPROPTYPE::default();
    let mut len = (value.len() * size_of::<u16>()) as u32;
    let status = ask(&mut kind, value.as_mut_ptr().cast(), &mut len);
    if status != CR_SUCCESS || kind != expected || !len.is_multiple_of(2) {
        return None;
    }
    value.truncate(len as usize / 2);
    (value.len() > 1 && value.ends_with(&[0])).then_some(value)
}

/// The usage pages and usages in a HID collection's hardware IDs. Windows gives
/// every collection one like `HID_DEVICE_UP:0001_U:0002`.
fn usages(ids: &[u16]) -> Vec<(u16, u16)> {
    ids.split(|unit| *unit == 0)
        .filter_map(|id| {
            let id = String::from_utf16(id).ok()?.to_ascii_uppercase();
            let (page, usage) = id.strip_prefix("HID_DEVICE_UP:")?.split_once("_U:")?;
            let number = |digits| u16::from_str_radix(digits, 16).ok();
            Some((number(page)?, number(usage)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{input::device_interfaces, text::to_wide};
    use windows::Win32::Devices::HumanInterfaceDevice::GUID_DEVINTERFACE_HID;

    fn list(ids: &[&str]) -> Vec<u16> {
        let mut list: Vec<u16> = ids.iter().flat_map(|id| to_wide(id)).collect();
        list.push(0);
        list
    }

    #[test]
    fn a_collections_identifiers_say_what_it_is_for() {
        for (own, usage, controller) in [
            ("HID_DEVICE_UP:0001_U:0002", (1, 2), false),
            ("HID_DEVICE_UP:0001_U:0006", (1, 6), false),
            ("HID_DEVICE_UP:000C_U:0001", (0xc, 1), false),
            ("HID_DEVICE_UP:000D_U:0005", (0xd, 5), false),
            ("HID_DEVICE_UP:FF00_U:0005", (0xff00, 5), false),
            ("HID_DEVICE_UP:0001_U:0004", (1, 4), true),
            ("hid_device_up:0001_u:0005", (1, 5), true),
            ("HID_DEVICE_UP:0001_U:0008", (1, 8), true),
        ] {
            let ids = list(&[r"HID\VID_046D&PID_C547&MI_00", own, "HID_DEVICE"]);
            assert_eq!(usages(&ids), [usage], "{own}");
            assert_eq!(counts(Some(&ids)), controller, "{own}");
        }
        for unnamed in ["HID_DEVICE_SYSTEM_VHF", "HID_DEVICE_UP:0001", "HID_DEVICE"] {
            assert!(counts(Some(&list(&[unnamed]))), "{unnamed}");
        }
    }

    #[test]
    fn a_device_nothing_is_known_about_counts_as_a_controller() {
        let nobody = to_wide(r"\\?\HID#VID_0000&PID_0000#0#{4d1e55b2-f16f-11cf-88cb-001111000030}");
        assert_eq!(hardware_ids(&nobody), None);
        assert!(may_be_controller(&nobody));
        assert!(may_be_controller(&nobody[..nobody.len() - 1]));
        assert!(may_be_controller(&[]));
    }

    /// Every one Windows lists, so none would end a game only for being unreadable.
    #[test]
    fn windows_names_the_purpose_of_each_present_device() {
        for name in device_interfaces(&GUID_DEVINTERFACE_HID, None).unwrap() {
            let ids = hardware_ids(&name).unwrap();
            assert_eq!(usages(&ids).len(), 1, "{}", String::from_utf16_lossy(&ids));
        }
    }
}
