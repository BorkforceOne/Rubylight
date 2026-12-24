//! Windows settings Workstation Mode needs.
use crate::workstation::unsupported;
use anyhow::Result;
use std::{fs::File, path::Path};

pub fn policy_exists(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) => {
            anyhow::ensure!(meta.is_file(), "not a regular policy file");
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error.into()),
    }
}

/// Reading an existing policy is independent of starting a Windows child
/// session. Reject links and files writable by other users.
pub fn pin_policy(path: &Path, directory: bool) -> Result<File> {
    use crate::user_folder::{open_below, open_directory};
    use std::os::unix::fs::MetadataExt;
    let file = if directory {
        open_directory(path)?
    } else {
        let root = open_directory(path.parent().ok_or_else(unsupported)?)?;
        let name = path
            .file_name()
            .and_then(|v| v.to_str())
            .ok_or_else(unsupported)?;
        open_below(&root, &[name], libc::O_RDONLY)?
    };
    let meta = file.metadata()?;
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    anyhow::ensure!(
        (directory || meta.is_file()) && meta.uid() == uid && meta.mode() & 0o022 == 0,
        "work policy must be private to the host user"
    );
    Ok(file)
}
pub fn enable_children() -> Result<()> {
    Err(unsupported())
}
pub fn disable_clipboard_sync() -> Result<()> {
    Err(unsupported())
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardPreflight {
    Clear,
    HistoryEnabled,
    RoamingEnabled,
    BothEnabled,
    Unknown,
}
pub fn clipboard_privacy_preflight() -> ClipboardPreflight {
    ClipboardPreflight::Unknown
}
