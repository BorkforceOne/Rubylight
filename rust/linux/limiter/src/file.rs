//! The file through which the host tells games how fast they may draw. Both sides
//! map the same 16 bytes, so a new limit counts from the next frame.
//!
//! The host writes it in place and never makes it shorter: a game that has it mapped would crash.
pub const LENGTH: usize = 16;
/// Where a game finds the file that was not told it: a link in the home folder, which the host
/// points at its own file. The container Steam runs games in has the same home folder.
pub fn link() -> Option<std::path::PathBuf> {
    Some(std::env::home_dir()?.join(".local/state/rubylight/frame-limit"))
}
/// The last digit is the layout's version.
const MAGIC: [u8; 8] = *b"RLLIMIT1";

/// The file for a limit in thousandths of a frame a second, 0 for none.
#[allow(dead_code, reason = "the host's side")]
pub fn contents(millihertz: u32) -> [u8; LENGTH] {
    let period = 1_000_000_000_000_u64
        .checked_div(u64::from(millihertz))
        .unwrap_or(0);
    let mut bytes = [0; LENGTH];
    bytes[..8].copy_from_slice(&MAGIC);
    bytes[8..].copy_from_slice(&period.to_ne_bytes());
    bytes
}
/// Validate before mapping or updating an existing file. Steam may use the host's public symlink.
pub fn valid(file: &std::fs::File) -> std::io::Result<bool> {
    use std::os::unix::fs::{FileExt, MetadataExt};
    let info = file.metadata()?;
    // SAFETY: geteuid has no preconditions.
    let uid = unsafe { libc::geteuid() };
    if !info.is_file()
        || info.uid() != uid
        || info.nlink() != 1
        || info.mode() & 0o022 != 0
        || info.len() != LENGTH as u64
    {
        return Ok(false);
    }
    let mut magic = [0; 8];
    file.read_exact_at(&mut magic, 0)?;
    Ok(magic == MAGIC)
}
