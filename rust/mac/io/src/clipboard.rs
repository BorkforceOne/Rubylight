//! Clipboard operations stay unavailable without reading the pasteboard.
use anyhow::{Result, bail};
use std::path::PathBuf;
pub fn sequence() -> u32 {
    0
}
pub fn read() -> Result<String> {
    bail!("Clipboard access isn't available on macOS yet")
}
pub fn write(_text: &str) -> Result<()> {
    bail!("Clipboard access isn't available on macOS yet")
}
pub fn prepare_write(_text: &str) -> Result<impl FnOnce() -> Result<()> + use<>> {
    Err::<fn() -> Result<()>, _>(anyhow::anyhow!(
        "Clipboard access isn't available on macOS yet"
    ))
}
pub fn read_png(_max_bytes: usize) -> Result<Option<Vec<u8>>> {
    bail!("Clipboard access isn't available on macOS yet")
}
pub fn write_png(_png: &[u8]) -> Result<()> {
    bail!("Clipboard access isn't available on macOS yet")
}
pub fn write_text_and_png(_text: &str, _png: &[u8]) -> Result<()> {
    bail!("Clipboard access isn't available on macOS yet")
}
pub fn has_files() -> bool {
    false
}
pub fn read_files() -> Result<Vec<PathBuf>> {
    bail!("Clipboard access isn't available on macOS yet")
}
pub fn write_files(_paths: &[PathBuf]) -> Result<()> {
    bail!("Clipboard access isn't available on macOS yet")
}
