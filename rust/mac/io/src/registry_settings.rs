//! Per-device game settings kept in the Windows registry. macOS has none.
use anyhow::{Result, bail};
use butterpollo_session::game_settings::RegistrySnapshot;

const NONE: &str = "registry game settings are not available on macOS; choose the game's files";

pub fn export_key(_canonical: &str) -> Result<RegistrySnapshot> {
    bail!(NONE)
}
pub fn import_key(_canonical: &str, _snapshot: &RegistrySnapshot) -> Result<()> {
    bail!(NONE)
}
pub fn export_key_unimpersonated(canonical: &str) -> Result<RegistrySnapshot> {
    export_key(canonical)
}
pub fn import_key_unimpersonated(canonical: &str, snapshot: &RegistrySnapshot) -> Result<()> {
    import_key(canonical, snapshot)
}
