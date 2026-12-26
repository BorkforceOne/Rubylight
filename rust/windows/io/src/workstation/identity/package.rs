//! The Store package a process runs as, compared with the package its approved program is in.
//!
//! The path of a program in `WindowsApps` names a package, and Windows gives a process its
//! package when it starts and keeps it in the process's token. A process that shows an approved
//! program's path but runs without that package, or as another one, is not the approved app.

use super::raw;
use anyhow::{Result, bail, ensure};
use butterpollo_session::workstation::store_app::StoreProgram;
use std::os::windows::io::OwnedHandle;
use windows::{
    Win32::{
        Foundation::{APPMODEL_ERROR_NO_PACKAGE, ERROR_SUCCESS},
        Storage::Packaging::Appx::{GetPackageFullName, PACKAGE_FULL_NAME_MAX_LENGTH},
    },
    core::PWSTR,
};

/// Refuse a process of an approved Store app that does not run as exactly its package, version
/// included. Programs outside `WindowsApps` have no package to compare.
pub(in crate::workstation) fn verify(process: &OwnedHandle, launch_path: &str) -> Result<()> {
    match StoreProgram::parse(launch_path) {
        Some(approved) => validate(&approved.full_name, running_package(process)?.as_deref()),
        None => Ok(()),
    }
}

fn validate(approved: &str, running: Option<&str>) -> Result<()> {
    ensure!(
        running.is_some_and(|running| running.eq_ignore_ascii_case(approved)),
        "workstation application does not run as its approved package"
    );
    Ok(())
}

/// The full name of the package this process runs as, or `None` for an ordinary program.
fn running_package(process: &OwnedHandle) -> Result<Option<String>> {
    let mut name = [0u16; PACKAGE_FULL_NAME_MAX_LENGTH as usize + 1];
    let mut length = name.len() as u32;
    // SAFETY: `process` is a live query-capable process handle, `name` is writable for `length`
    // UTF-16 code units, and `length` is a live local.
    let result =
        unsafe { GetPackageFullName(raw(process), &mut length, Some(PWSTR(name.as_mut_ptr()))) };
    if result == APPMODEL_ERROR_NO_PACKAGE {
        return Ok(None);
    }
    // The length counts the closing zero.
    let end = (length as usize).saturating_sub(1);
    if result != ERROR_SUCCESS || end == 0 || end >= name.len() {
        bail!("cannot read the package of a workstation application");
    }
    Ok(Some(String::from_utf16(&name[..end])?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::io::{AsHandle, OwnedHandle};

    const APPROVED: &str = "Microsoft.Paint_11.2508.361.0_x64__8wekyb3d8bbwe";

    #[test]
    fn only_the_approved_package_in_its_version_passes() {
        validate(APPROVED, Some(APPROVED)).unwrap();
        validate(APPROVED, Some(&APPROVED.to_uppercase())).unwrap();
        for other in [
            None,
            Some(""),
            Some("Microsoft.Paint_11.2508.362.0_x64__8wekyb3d8bbwe"),
            Some("Microsoft.Paint_11.2508.361.0_x64__1234567890abc"),
            Some("Contoso.Paint_11.2508.361.0_x64__8wekyb3d8bbwe"),
        ] {
            assert!(validate(APPROVED, other).is_err(), "{other:?}");
        }
    }

    /// This test is an ordinary program: it passes as one, and never as a Store app, whatever
    /// path it claims.
    #[test]
    fn a_process_without_a_package_is_no_store_app() {
        let mut child = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", "pause"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let process: OwnedHandle = child.as_handle().try_clone_to_owned().unwrap();
        let ordinary = verify(&process, r"C:\Windows\System32\cmd.exe");
        let claimed = verify(
            &process,
            &format!(r"C:\Program Files\WindowsApps\{APPROVED}\PaintApp\mspaint.exe"),
        );
        child.kill().unwrap();
        child.wait().unwrap();
        ordinary.unwrap();
        assert!(claimed.is_err());
    }
}
