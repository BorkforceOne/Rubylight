//! Playnite is a Windows program. It is never found here; the games it would list come from
//! the launchers themselves ([`crate::library`]).
use anyhow::{Result, bail};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::mpsc,
};

pub const PROCESSES: [&str; 2] = ["Playnite.DesktopApp.exe", "Playnite.FullscreenApp.exe"];
pub use crate::process::session_processes;
pub fn running() -> Option<(u32, PathBuf)> {
    None
}
pub fn install_dir(_state: &Path) -> Option<PathBuf> {
    None
}
/// A wall-clock time on this PC (Unix seconds as if it were UTC) as Unix seconds.
pub fn local_to_utc(wall: i64) -> Option<i64> {
    // SAFETY: both calls get live structures.
    unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        if libc::gmtime_r(&wall, &mut parts).is_null() {
            return None;
        }
        parts.tm_isdst = -1;
        match libc::mktime(&mut parts) {
            -1 => None,
            time => Some(time),
        }
    }
}
pub fn executable(_dir: &Path) -> Option<PathBuf> {
    None
}
pub fn extensions_dir(_state: &Path) -> Option<PathBuf> {
    None
}
pub fn launch(
    _program: &Path,
    _args: &[&str],
    _environment: &BTreeMap<String, String>,
) -> Result<()> {
    bail!("Playnite needs Windows and is not available on Linux")
}
/// A connection to the plugin, which is never there.
pub struct Pipe {
    pub lines: mpsc::Receiver<String>,
    never: std::convert::Infallible,
}
impl Pipe {
    pub fn connect(_hello: &serde_json::Value) -> Result<Self> {
        bail!("Playnite needs Windows and is not available on Linux")
    }
    pub fn connect_cancellable(
        hello: &serde_json::Value,
        _cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Self> {
        Self::connect(hello)
    }
    pub fn send(&self, _message: &serde_json::Value) -> Result<()> {
        match self.never {}
    }
}

pub fn can_restore_desktop() -> bool {
    false
}
pub fn shutting_down() -> bool {
    false
}
pub fn menu_visible(_pid: u32) -> bool {
    false
}
pub fn focus_menu(_pid: u32) -> bool {
    false
}
