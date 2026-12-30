//! Steam account selection. Switching accounts isn't available on macOS yet, so no installation
//! is offered for it and Steam keeps the account it has.
use anyhow::{Result, bail};
use butterpollo_session::steam::{Process, accounts::switch::Client};
use std::path::{Path, PathBuf};

pub fn installation() -> Option<PathBuf> {
    None
}
pub fn user() -> Option<String> {
    crate::process::user_sid()
}
pub fn list(_root: &Path) -> Option<String> {
    None
}
pub fn automatic() -> String {
    String::new()
}
/// A running client is never taken for one that may be closed: which account it has is not known.
pub fn client(processes: &[Process]) -> Client {
    if processes
        .iter()
        .any(|p| p.started != 0 && (p.name == super::CLIENT || p.name == super::HELPER))
    {
        Client::Starting
    } else {
        Client::Closed
    }
}
pub fn game_runs() -> Option<bool> {
    None
}
/// macOS has no Windows registry keys to clear.
pub fn marks() -> usize {
    0
}
pub fn clear_marks() -> Result<()> {
    Ok(())
}
pub fn choose(_root: &Path, _login: &str, _text: &str) -> Result<()> {
    bail!("Steam account switching isn't available on macOS yet")
}
