//! Windows trust checks and explicit local owner repairs for Work setup.
use anyhow::{Result, ensure};
use std::{
    fs::{File, OpenOptions},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
};
use windows::{
    Win32::{
        Foundation::{HANDLE, HLOCAL, LocalFree},
        Security::{
            Authorization::{GetSecurityInfo, SE_FILE_OBJECT},
            *,
        },
        Storage::FileSystem::*,
        System::{Registry::*, RemoteDesktop::WTSEnableChildSessions},
    },
    core::{Owned, w},
};

struct Descriptor(PSECURITY_DESCRIPTOR);
impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: GetSecurityInfo allocated the descriptor with LocalAlloc.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(self.0.0)));
        }
    }
}

fn trusted(sid: PSID) -> bool {
    // SAFETY: SID storage is owned by the live security descriptor.
    unsafe {
        !sid.is_invalid()
            && IsValidSid(sid).as_bool()
            && (IsWellKnownSid(sid, WinLocalSystemSid).as_bool()
                || IsWellKnownSid(sid, WinBuiltinAdministratorsSid).as_bool())
    }
}

/// Even the absence check runs under non-deletable, non-reparse ancestor pins.
pub fn policy_exists(path: &Path) -> Result<bool> {
    let _pins = super::share::pin_directories(
        path.parent()
            .ok_or_else(|| anyhow::anyhow!("missing profile"))?,
    )?;
    match std::fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Keep the directory fixed until the caller finishes loading or saving.
/// The file is checked separately, since it can have a protected DACL.
pub fn pin_policy(path: &Path, directory: bool) -> Result<Vec<File>> {
    // Use the host identity, never the interactive user's share token.
    let mut pins = if directory {
        super::share::pin_directories(path)?
    } else {
        super::share::pin_directories(
            path.parent()
                .ok_or_else(|| anyhow::anyhow!("missing profile"))?,
        )?
    };
    let file = OpenOptions::new()
        .access_mode(READ_CONTROL.0 | FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_dir() == directory && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
    );
    let expected = crate::user_folder::verbatim(path)?;
    use std::os::windows::ffi::OsStringExt;
    ensure!(crate::user_folder::same_name(
        &crate::user_folder::final_path(&file)?,
        &std::ffi::OsString::from_wide(&expected)
    ));
    if !directory {
        super::share::regular(&file)?;
    }
    let mut owner = PSID::default();
    let mut acl = std::ptr::null_mut();
    let mut sd = Descriptor(PSECURITY_DESCRIPTOR::default());
    // SAFETY: the owner and ACL borrow sd. Reject unsupported ACE types
    // and null ACLs, which would otherwise grant unrestricted access.
    unsafe {
        GetSecurityInfo(
            HANDLE(file.as_raw_handle()),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            Some(&mut acl),
            None,
            Some(&mut sd.0),
        )
        .ok()?;
        ensure!(trusted(owner) && !acl.is_null() && IsValidAcl(acl).as_bool());
        for i in 0..u32::from((*acl).AceCount) {
            let mut raw = std::ptr::null_mut();
            GetAce(acl, i, &mut raw)?;
            ensure!(!raw.is_null());
            let header = &*raw.cast::<ACE_HEADER>();
            if header.AceType == 1 {
                continue;
            } // ACCESS_DENIED_ACE_TYPE
            ensure!(
                header.AceType == 0
                    && usize::from(header.AceSize) >= size_of::<ACCESS_ALLOWED_ACE>()
            );
            let ace_mask = (&raw const (*raw.cast::<ACCESS_ALLOWED_ACE>()).Mask).read();
            // Generic write/all, WRITE_OWNER, WRITE_DAC, DELETE, add,
            // delete-child, append and attribute writes.
            if ace_mask & 0x500d_0156 != 0 {
                let sid = PSID(
                    raw.cast::<u8>()
                        .add(std::mem::offset_of!(ACCESS_ALLOWED_ACE, SidStart))
                        .cast(),
                );
                ensure!(trusted(sid));
            }
        }
    }
    pins.push(file);
    Ok(pins)
}

pub fn enable_children() -> Result<()> {
    ensure!(crate::process::is_system());
    // SAFETY: explicit local repair. Never enable RDP or change NLA or firewall policy.
    unsafe {
        WTSEnableChildSessions(true).ok()?;
    }
    ensure!(crate::workstation::inventory()?.child_sessions_enabled == Some(true));
    Ok(())
}

pub fn disable_clipboard_sync() -> Result<()> {
    ensure!(crate::process::current_session()? == crate::process::console_session());
    crate::user_folder::as_user(|| -> Result<()> {
        // SAFETY: open the impersonated user's hive explicitly. Never use
        // cached HKCU, the SYSTEM profile, or change machine-wide policy.
        unsafe {
            let mut hive = HKEY::default();
            RegOpenCurrentUser((KEY_READ | KEY_WRITE).0, &mut hive).ok()?;
            let hive = Owned::new(hive);
            let mut key = HKEY::default();
            RegCreateKeyExW(
                *hive,
                w!(r"Software\Microsoft\Clipboard"),
                None,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE | KEY_QUERY_VALUE,
                None,
                &mut key,
                None,
            )
            .ok()?;
            let key = Owned::new(key);
            for name in [w!("EnableCloudClipboard"), w!("EnableClipboardHistory")] {
                RegSetValueExW(*key, name, None, REG_DWORD, Some(&[0; 4])).ok()?;
                let mut value = u32::MAX;
                let mut len = 4;
                RegGetValueW(
                    *key,
                    None,
                    name,
                    RRF_RT_REG_DWORD,
                    None,
                    Some((&raw mut value).cast()),
                    Some(&mut len),
                )
                .ok()?;
                ensure!(len == 4 && value == 0);
            }
        }
        Ok(())
    })??;
    // The child WinRT privacy watch must independently confirm both values.
    Ok(())
}
