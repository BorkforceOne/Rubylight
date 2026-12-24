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

/// Setup availability is distinct from a successful session measurement.
pub fn installed(audio: bool) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let available = |name: &str| {
        std::fs::metadata(format!("/usr/bin/{name}"))
            .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
    };
    ["bwrap", "Xvfb", "openbox", "dbus-daemon"]
        .into_iter()
        .all(available)
        && (!audio
            || ["pipewire", "pipewire-pulse", "wireplumber"]
                .into_iter()
                .all(available))
}

pub const DESKTOP_REQUIRED: &str =
    "Work needs Bubblewrap, Xvfb, Openbox and D-Bus. Install the missing programs and check again.";
pub const AUDIO_REQUIRED: &str = "Work audio needs PipeWire, pipewire-pulse and WirePlumber.";

pub fn preflight(audio: bool) -> Result<(), &'static str> {
    if !installed(false) {
        return Err(DESKTOP_REQUIRED);
    }
    if audio && !installed(true) {
        return Err(AUDIO_REQUIRED);
    }
    signed_in()
}

pub fn signed_in() -> Result<(), &'static str> {
    super::sandbox::Login::current()
        .map(|_| ())
        .map_err(|_| "Sign in to an unlocked graphical desktop on this PC and check Work again.")
}

/// Bubblewrap keeps the profile lock until its PID namespace is gone. Never
/// adopt or kill a session on the strength of a recovery file.
pub fn confirm_closed(profile: &Path) -> Result<()> {
    super::sandbox::closed(profile, true)
}
