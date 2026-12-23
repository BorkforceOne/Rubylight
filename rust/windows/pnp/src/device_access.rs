//! Who may open a device: the access list recorded for it, which Windows puts on it as it starts,
//! and the list on the running device, which is what counts. Setup includes this module too, so it
//! uses no other module and nothing from `cfgmgr32.dll`, which setup only loads from System32.

use anyhow::{Context, Result, ensure};
use windows::{
    Win32::{
        Devices::DeviceAndDriverInstallation::{
            DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO, SETUP_DI_GET_CLASS_DEVS_FLAGS,
            SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA,
            SPDRP_SECURITY_SDS, SetupDiCreateDeviceInfoList, SetupDiDestroyDeviceInfoList,
            SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW, SetupDiGetDeviceInstanceIdW,
            SetupDiGetDeviceInterfaceDetailW, SetupDiOpenDeviceInfoW,
            SetupDiSetDeviceRegistryPropertyW,
        },
        Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree},
        Security::{
            Authorization::{
                ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo,
                SDDL_REVISION_1, SE_KERNEL_OBJECT,
            },
            DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
        },
        Storage::FileSystem::{
            CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
            READ_CONTROL,
        },
    },
    core::{GUID, HSTRING, PCWSTR, PWSTR},
};

/// Who may open Rubylight's virtual gamepad device: SYSTEM, which the Rubylight service runs as,
/// administrators, and the account group Windows runs user-mode drivers in (`UD`). The driver
/// package has the same list.
pub const GAMEPAD_ACCESS: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GA;;;UD)";
/// More devices than any PC has of one kind.
const MAX_DEVICES: u32 = 64;
/// The accounts the lists here name, in both spellings Windows uses in a list it returns: SYSTEM,
/// LOCAL SERVICE, Administrators, and the group user-mode drivers run in.
const ACCOUNTS: [(&str, &str); 4] = [
    ("SY", "S-1-5-18"),
    ("LS", "S-1-5-19"),
    ("BA", "S-1-5-32-544"),
    ("UD", "S-1-5-84-0-0-0-0-0"),
];

/// The accounts the access list `sddl` lets in; None for no list or one this cannot read.
fn accounts(sddl: &str) -> Option<Vec<&str>> {
    let (_, list) = sddl.split_once("D:")?;
    if list.contains("NO_ACCESS_CONTROL") {
        return None;
    }
    let mut found = Vec::new();
    for entry in list.split('(').skip(1) {
        // type;flags;rights;object;inherited object;account
        let mut fields = entry.split(')').next()?.split(';');
        // Denials, plainly or for an object, a callback or both.
        if matches!(fields.next()?, "D" | "OD" | "XD") {
            continue;
        }
        let account = fields.nth(4).filter(|account| !account.is_empty())?;
        found.push(
            ACCOUNTS
                .iter()
                .find(|(alias, _)| *alias == account)
                .map_or(account, |(_, sid)| *sid),
        );
    }
    Some(found)
}

/// The first account the list `running` lets in and `wanted` doesn't. A list this cannot read
/// counts as open to everyone.
pub fn others(running: &str, wanted: &str) -> Option<String> {
    let Some(running) = accounts(running) else {
        return Some("everyone".to_owned());
    };
    let wanted = accounts(wanted).unwrap_or_default();
    running
        .into_iter()
        .find(|account| !wanted.contains(account))
        .map(str::to_owned)
}

struct DeviceSet(HDEVINFO);
impl Drop for DeviceSet {
    fn drop(&mut self) {
        // SAFETY: this value owns the set and destroys it once.
        let _ = unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}
struct Device(HANDLE);
impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: this value owns the handle and closes it once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Record `list` for the device `instance_id`, for its next start.
pub fn record(instance_id: &str, list: &str) -> Result<()> {
    let list: Vec<u8> = list
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut device = SP_DEVINFO_DATA {
        cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
        ..Default::default()
    };
    // SAFETY: the instance ID is NUL-terminated and outlives the call, `device` is sized and
    // belongs to the live set, and `list` is NUL-terminated UTF-16 passed with its length.
    unsafe {
        let set = DeviceSet(SetupDiCreateDeviceInfoList(None, None)?);
        SetupDiOpenDeviceInfoW(
            set.0,
            &HSTRING::from(instance_id),
            None,
            0,
            Some(&mut device),
        )
        .with_context(|| format!("opening the device {instance_id}"))?;
        SetupDiSetDeviceRegistryPropertyW(set.0, &mut device, SPDRP_SECURITY_SDS, Some(&list))
            .with_context(|| format!("limiting who may open {instance_id}"))
    }
}

/// Does `record` for each of `devices`, also after one that fails: a device that is gone must not
/// keep the one in use from its list. Returns the devices it worked for and the first error.
pub fn record_each(
    devices: Vec<String>,
    mut record: impl FnMut(&str) -> Result<()>,
) -> (Vec<String>, Option<anyhow::Error>) {
    let mut recorded = Vec::new();
    let mut failed = None;
    for device in devices {
        match record(&device) {
            Ok(()) => recorded.push(device),
            Err(error) => failed = failed.or(Some(error)),
        }
    }
    (recorded, failed)
}

/// The instance IDs of the devices that offer `interface`, running or not.
pub fn instance_ids(interface: &GUID) -> Result<Vec<String>> {
    let mut ids = Vec::new();
    each(interface, DIGCF_DEVICEINTERFACE, |set, _, device| {
        let id = instance_id(set, device)?;
        if !ids.contains(&id) {
            ids.push(id);
        }
        Ok(())
    })?;
    Ok(ids)
}

fn instance_id(set: HDEVINFO, device: &SP_DEVINFO_DATA) -> Result<String> {
    let mut id = [0u16; 512];
    // SAFETY: `device` belongs to the live set and the buffer is writable for its length.
    unsafe { SetupDiGetDeviceInstanceIdW(set, device, Some(&mut id), None)? };
    let length = id.iter().position(|c| *c == 0).unwrap_or(id.len());
    Ok(String::from_utf16(&id[..length])?)
}

/// The access list on each running device that offers `interface`, in SDDL.
pub fn running_lists(interface: &GUID) -> Result<Vec<String>> {
    Ok(running(interface)?
        .into_iter()
        .map(|(_, list)| list)
        .collect())
}

/// The instance ID of each running device that offers `interface`, with its access list.
pub fn running(interface: &GUID) -> Result<Vec<(String, String)>> {
    let mut devices = Vec::new();
    each(
        interface,
        DIGCF_DEVICEINTERFACE | DIGCF_PRESENT,
        |set, path, device| {
            devices.push((instance_id(set, device)?, list_of(path)?));
            Ok(())
        },
    )?;
    Ok(devices)
}

/// Calls `look` with the path and the device of each device that offers `interface`.
fn each(
    interface: &GUID,
    flags: SETUP_DI_GET_CLASS_DEVS_FLAGS,
    mut look: impl FnMut(HDEVINFO, PCWSTR, &SP_DEVINFO_DATA) -> Result<()>,
) -> Result<()> {
    // SAFETY: the sized structures and the aligned detail buffer stay live through each call, and
    // `look` reads the path inside that buffer.
    unsafe {
        let set = DeviceSet(SetupDiGetClassDevsW(
            Some(interface),
            PCWSTR::null(),
            None,
            flags,
        )?);
        for index in 0..MAX_DEVICES {
            let mut offered = SP_DEVICE_INTERFACE_DATA {
                cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                ..Default::default()
            };
            if SetupDiEnumDeviceInterfaces(set.0, None, interface, index, &mut offered).is_err() {
                break;
            }
            let mut size = 0;
            // Fails with the size needed, which is what matters.
            let _ =
                SetupDiGetDeviceInterfaceDetailW(set.0, &offered, None, 0, Some(&mut size), None);
            ensure!(
                (8..=65536).contains(&size),
                "invalid device interface path length"
            );
            let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
            let detail = buffer
                .as_mut_ptr()
                .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            let mut device = SP_DEVINFO_DATA {
                cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                ..Default::default()
            };
            SetupDiGetDeviceInterfaceDetailW(
                set.0,
                &offered,
                Some(detail),
                size,
                None,
                Some(&mut device),
            )?;
            let path = PCWSTR(
                buffer
                    .as_ptr()
                    .cast::<u8>()
                    .add(std::mem::offset_of!(
                        SP_DEVICE_INTERFACE_DETAIL_DATA_W,
                        DevicePath
                    ))
                    .cast(),
            );
            look(set.0, path, &device)?;
        }
    }
    Ok(())
}

/// The access list on the running device at `path`, a NUL-terminated string that stays live.
fn list_of(path: PCWSTR) -> Result<String> {
    // SAFETY: the caller keeps `path` live; the descriptor and the text are each freed once after
    // use, and the handle closes itself.
    unsafe {
        // Only the right to read the list, and closed at once: an open handle would keep Windows
        // from restarting the device.
        let device = Device(
            CreateFileW(
                path,
                READ_CONTROL.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
            .context("opening the device")?,
        );
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        GetSecurityInfo(
            device.0,
            SE_KERNEL_OBJECT,
            DACL_SECURITY_INFORMATION,
            None,
            None,
            None,
            None,
            Some(&mut descriptor),
        )
        .ok()
        .context("reading the access list")?;
        let mut text = PWSTR::null();
        let converted = ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut text,
            None,
        );
        let _ = LocalFree(Some(HLOCAL(descriptor.0)));
        converted.context("reading the access list")?;
        let list = text.to_string();
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
        list.context("reading the access list")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WANTED: &str = GAMEPAD_ACCESS;

    #[test]
    fn a_device_that_cannot_be_recorded_does_not_keep_the_next_from_its_list() {
        let devices = ["gone", "in use", "gone too"].map(str::to_owned);
        let (recorded, failed) = record_each(devices.into(), |device| {
            ensure!(!device.starts_with("gone"), "no {device}");
            Ok(())
        });
        assert_eq!(recorded, ["in use"]);
        assert_eq!(failed.unwrap().to_string(), "no gone");
        let (recorded, failed) = record_each(vec!["in use".into()], |_| Ok(()));
        assert!(recorded.len() == 1 && failed.is_none());
    }

    #[test]
    fn only_the_accounts_of_the_wanted_list_may_open_a_device() {
        assert_eq!(others(WANTED, WANTED), None);
        // As Windows returns it, by SID, and with fewer accounts than wanted.
        assert_eq!(
            others(
                "D:P(A;;GA;;;S-1-5-18)(A;;0x1f01ff;;;S-1-5-32-544)(A;;GA;;;S-1-5-84-0-0-0-0-0)",
                WANTED
            ),
            None
        );
        assert_eq!(others("D:P(A;;GA;;;SY)", WANTED), None);
        // Anyone else counts, whatever the rights: groups and a named account.
        for account in ["IU", "BU", "WD", "AU", "S-1-5-21-1-2-3-1001"] {
            assert_eq!(
                others(
                    &format!("D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GR;;;{account})(A;;GA;;;UD)"),
                    WANTED
                ),
                Some(account.into())
            );
        }
        // An account another list names, by its SID in both.
        assert_eq!(others("D:P(A;;GRGW;;;LS)", WANTED), Some("S-1-5-19".into()));
        assert_eq!(others("D:P(A;;GR;;;S-1-5-19)", "D:P(A;;GRGW;;;LS)"), None);
        // A denial lets nobody in, and neither does an empty list.
        assert_eq!(others("D:P(D;;GA;;;WD)(A;;GA;;;SY)", WANTED), None);
        assert_eq!(others("D:P", WANTED), None);
        // No list at all, or one that cannot be read, is open to everyone.
        for list in ["", "O:SYG:SY", "D:NO_ACCESS_CONTROL", "D:(A;;GA)"] {
            assert_eq!(others(list, WANTED), Some("everyone".into()), "{list}");
        }
    }
}
