//! Who may use usbip-win2, the USB driver setup can install for USB audio, haptics and forwarded
//! USB devices. A copy that Rubylight installed is limited to the Rubylight service, administrators
//! and the driver's own shutdown task. A copy somebody else installed stays as it is. The driver
//! sets its access list in its own code, so the limit is a property of the installed device: setup
//! records it after each driver step, and the host does after a repair and as it starts, because a
//! Windows upgrade can install the device again. Setup includes this module too.

use crate::device_access::{instance_ids, others, record, record_each, running_lists};
use anyhow::Result;
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        Security::{
            CreateWellKnownSid, LookupAccountSidW, PSID, SECURITY_MAX_SID_SIZE, SID_NAME_USE,
            WinLocalSystemSid,
        },
        System::Registry::{
            HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
        },
    },
    core::{GUID, PCWSTR, PWSTR, w},
};

/// The interface the driver's client, and with it the host, opens.
pub const INTERFACE: GUID = GUID::from_u128(0xb4030c06_dc5f_4fcc_87eb_e5515a0935c0);
/// SYSTEM, which the Rubylight service runs as, administrators, and LOCAL SERVICE: the driver's
/// installer adds a task under that account that detaches all devices as Windows shuts down.
pub const ACCESS: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;GRGW;;;LS)";
/// How long the device may take to come back from a restart.
const SETTLE: Duration = Duration::from_secs(10);

/// What the driver's installer (Inno Setup) wrote down, where only administrators can.
const ENTRY: PCWSTR = w!(
    "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{199505b0-b93d-4521-a8c7-897818e0205a}_is1"
);
/// The components `rust/drivers/usbip/actions.ps1` installs, in the installer's own order.
const COMPONENTS: &str = "main,client";

#[derive(Default)]
struct Entry {
    /// The account that ran the installer.
    user: String,
    components: String,
    folder: String,
}

/// Whether Rubylight installed the copy that is there now. Setup's script always runs the installer
/// as SYSTEM, for the same components and folder; a person's copy names their own account.
pub fn installed_by_rubylight() -> bool {
    let read = |name| value(ENTRY, name).unwrap_or_default();
    let entry = Entry {
        user: read(w!("Inno Setup: User")),
        components: read(w!("Inno Setup: Selected Components")),
        folder: read(w!("InstallLocation")),
    };
    let Some(programs) = value(
        w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion"),
        w!("ProgramFilesDir"),
    ) else {
        return false;
    };
    is_ours(&entry, &system_name(), &programs)
}

/// `system`: what Windows calls the SYSTEM account in its own language.
fn is_ours(entry: &Entry, system: &str, programs: &str) -> bool {
    [system, "SYSTEM"]
        .iter()
        .any(|name| !name.is_empty() && entry.user.eq_ignore_ascii_case(name))
        && entry.components.eq_ignore_ascii_case(COMPONENTS)
        && entry
            .folder
            .trim_end_matches('\\')
            .eq_ignore_ascii_case(&format!("{}\\USBip", programs.trim_end_matches('\\')))
}

/// The first account besides those of [`ACCESS`] that a running device of the driver lets in; None
/// for a limited device and when none runs.
pub fn open_to() -> Result<Option<String>> {
    Ok(running_lists(&INTERFACE)?
        .iter()
        .find_map(|list| others(list, ACCESS)))
}

/// What [`limit`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limited {
    /// There is no device, or somebody else installed the driver.
    LeftAlone,
    /// The running device is limited, or none runs and the next start limits it.
    Done,
    /// The device runs on with its earlier list. The recorded one applies when Windows restarts next.
    Later,
    /// The device was stopped and doesn't run again until Windows restarts.
    RestartRequired,
}

/// Limits the device of a copy that Rubylight installed. `restart` restarts the devices with these
/// instance IDs, which drops what is attached to them, and answers whether that took effect without
/// restarting Windows; it only runs for a device that still has another list. `warn` hears of what
/// failed without deciding how this ends.
pub fn limit(
    restart: impl FnOnce(&[String]) -> Result<bool>,
    warn: impl Fn(&anyhow::Error),
) -> Result<Limited> {
    if !installed_by_rubylight() {
        return Ok(Limited::LeftAlone);
    }
    let devices = instance_ids(&INTERFACE)?;
    if devices.is_empty() {
        return Ok(Limited::LeftAlone);
    }
    let (recorded, failed) = record_each(devices, |device| record(device, ACCESS));
    let limited = if open_to()?.is_none() {
        Limited::Done
    } else {
        restarted(&recorded, restart, &warn)
    };
    ended(limited, failed, warn)
}

/// How [`limit`] ends once a list could not be recorded: that matters only if a device still runs
/// with another one, for which restarting Windows then changes nothing.
fn ended(
    limited: Limited,
    failed: Option<anyhow::Error>,
    warn: impl Fn(&anyhow::Error),
) -> Result<Limited> {
    match failed {
        Some(error) if limited == Limited::Later => Err(error),
        failed => {
            if let Some(error) = failed {
                warn(&error);
            }
            Ok(limited)
        }
    }
}

/// Restarts the `recorded` devices and waits for them. Their list is recorded, so a restart of
/// Windows applies it whatever goes wrong here.
fn restarted(
    recorded: &[String],
    restart: impl FnOnce(&[String]) -> Result<bool>,
    warn: impl Fn(&anyhow::Error),
) -> Limited {
    let restarted = restart(recorded).unwrap_or_else(|error| {
        warn(&error);
        false
    });
    let deadline = Instant::now() + SETTLE;
    loop {
        match running_lists(&INTERFACE) {
            Ok(lists) if !lists.is_empty() || Instant::now() >= deadline => {
                return settled(&lists, restarted);
            }
            Err(_) if Instant::now() >= deadline => return Limited::Later,
            _ => std::thread::sleep(Duration::from_millis(250)),
        }
    }
}

/// What the lists on the devices mean once they were `restarted`, or refused to. A device that kept
/// its earlier list was held open by a program.
fn settled(lists: &[String], restarted: bool) -> Limited {
    if lists.iter().any(|list| others(list, ACCESS).is_some()) {
        Limited::Later
    } else if lists.is_empty() && !restarted {
        Limited::RestartRequired
    } else {
        Limited::Done
    }
}

/// A string under HKEY_LOCAL_MACHINE, in the 64-bit view.
fn value(key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    // SAFETY: both names are static NUL-terminated strings, and `text` is writable for `size`
    // bytes; RegGetValueW NUL-terminates what it writes.
    let read = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key,
            name,
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if read != ERROR_SUCCESS {
        return None;
    }
    let length = text.iter().position(|c| *c == 0)?;
    String::from_utf16(&text[..length]).ok()
}

/// The SYSTEM account's name in the language of Windows; empty when Windows doesn't say.
fn system_name() -> String {
    let mut sid = [0u32; (SECURITY_MAX_SID_SIZE as usize).div_ceil(4)];
    let mut sid_size = size_of_val(&sid) as u32;
    let system = PSID(sid.as_mut_ptr().cast());
    let (mut name, mut domain) = ([0u16; 256], [0u16; 256]);
    let (mut name_len, mut domain_len) = (name.len() as u32, domain.len() as u32);
    let mut kind = SID_NAME_USE::default();
    // SAFETY: the SID buffer is aligned and has the size passed with it, and both text buffers are
    // as long as the lengths passed with them.
    let found = unsafe {
        CreateWellKnownSid(WinLocalSystemSid, None, Some(system), &mut sid_size).and_then(|()| {
            LookupAccountSidW(
                PCWSTR::null(),
                system,
                Some(PWSTR(name.as_mut_ptr())),
                &mut name_len,
                Some(PWSTR(domain.as_mut_ptr())),
                &mut domain_len,
                &mut kind,
            )
        })
    };
    match found {
        Ok(()) => String::from_utf16_lossy(&name[..(name_len as usize).min(name.len())]),
        Err(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(user: &str, components: &str, folder: &str) -> Entry {
        Entry {
            user: user.into(),
            components: components.into(),
            folder: folder.into(),
        }
    }

    #[test]
    fn only_a_copy_setup_installed_counts_as_ours() {
        const PROGRAMS: &str = "C:\\Program Files";
        const FOLDER: &str = "C:\\Program Files\\USBip\\";
        let ours = |entry: &Entry| is_ours(entry, "Système", PROGRAMS);
        assert!(ours(&entry("SYSTEM", "main,client", FOLDER)));
        assert!(ours(&entry("Système", "main,client", FOLDER)));
        // A person's own copy, another choice of components or folder, and no entry at all.
        assert!(!ours(&entry("Alex", "main,client", FOLDER)));
        assert!(!ours(&entry("SYSTEM", "main,client,gui", FOLDER)));
        assert!(!ours(&entry("SYSTEM", "main,client", "D:\\USBip\\")));
        assert!(!ours(&Entry::default()));
        // Windows didn't name the account: an entry without one still isn't ours.
        assert!(!is_ours(&entry("", "main,client", FOLDER), "", PROGRAMS));
    }

    #[test]
    fn only_a_device_that_stays_away_needs_windows_to_restart() {
        let limited = ACCESS.to_owned();
        let earlier = "D:P(A;;GA;;;SY)(A;;GRGW;;;BU)".to_owned();
        for restarted in [true, false] {
            let end = |lists: &[String]| settled(lists, restarted);
            assert_eq!(end(std::slice::from_ref(&limited)), Limited::Done);
            // It works as it is.
            assert_eq!(end(&[limited.clone(), earlier.clone()]), Limited::Later);
        }
        // Not running: it starts with the recorded list.
        assert_eq!(settled(&[], true), Limited::Done);
        assert_eq!(settled(&[], false), Limited::RestartRequired);
    }

    #[test]
    fn a_list_that_was_not_recorded_matters_only_for_a_device_that_is_still_open() {
        let failed = || Some(anyhow::anyhow!("gone"));
        let end = |limited, failed| {
            let warned = std::cell::Cell::new(false);
            let result = ended(limited, failed, |_| warned.set(true));
            (result.ok(), warned.get())
        };
        // Another device, which is not there: said, and the one in use is limited.
        assert_eq!(end(Limited::Done, failed()), (Some(Limited::Done), true));
        assert_eq!(end(Limited::Done, None), (Some(Limited::Done), false));
        assert_eq!(end(Limited::Later, failed()), (None, false));
        assert_eq!(end(Limited::Later, None), (Some(Limited::Later), false));
        assert_eq!(
            end(Limited::RestartRequired, failed()),
            (Some(Limited::RestartRequired), true)
        );
    }

    /// The driver's own shutdown task keeps its access.
    #[test]
    fn the_service_administrators_and_the_shutdown_task_may_use_the_driver() {
        for account in ["S-1-5-18", "S-1-5-32-544", "S-1-5-19"] {
            assert_eq!(others(&format!("D:(A;;GRGW;;;{account})"), ACCESS), None);
        }
        assert!(others("D:(A;;GR;;;BU)", ACCESS).is_some());
    }

    /// `is_ours` compares with what the install script asks for.
    #[test]
    fn the_install_script_chooses_the_components_and_the_folder_this_looks_for() {
        let script = include_str!("../../../drivers/usbip/actions.ps1");
        assert!(script.contains(&format!("/COMPONENTS=\"{COMPONENTS}\"")));
        assert!(script.contains("Join-Path $env:ProgramFiles 'USBip'"));
    }
}
