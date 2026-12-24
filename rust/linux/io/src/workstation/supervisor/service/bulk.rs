//! Only absolute paths in the worker's Documents mount cross the local RPC.
//! The supervisor maps that namespace to its own separately authorized share.
use anyhow::{Context, Result, ensure};
use butterpollo_session::file_transfer;
pub use butterpollo_session::workstation::supervisor::rpc::bulk::*;
use std::path::{Path, PathBuf};

pub const DOCUMENTS: &str = "/home/work/Documents";
const MAX_FILES: usize = 128;

fn validate(paths: &[PathBuf]) -> Result<()> {
    ensure!((1..=MAX_FILES).contains(&paths.len()));
    let mut seen = std::collections::HashSet::with_capacity(paths.len());
    for path in paths {
        // Path::components normalizes internal "." and duplicate separators.
        // Compare the original spelling, including every folder boundary.
        let name = path.to_str().context("invalid Work file name")?;
        let relative = name
            .strip_prefix(DOCUMENTS)
            .and_then(|tail| tail.strip_prefix('/'))
            .context("outside Work Documents")?;
        ensure!(
            name.len() < libc::PATH_MAX as usize
                && !file_transfer::folder_path(relative)?.is_empty()
                && seen.insert(path)
        );
    }
    Ok(())
}

pub fn paths(paths: &[PathBuf]) -> Result<Payload> {
    validate(paths)?;
    Payload::files(Bytes(crate::clipboard::uris(paths)))
}

pub fn into_paths(data: Payload) -> Result<Vec<PathBuf>> {
    decode(data.file_data()?)
}

/// One malformed entry rejects the whole list. Never silently omit a file or
/// turn a remote authority or escaped separator into a local path.
pub(in crate::workstation) fn decode(bytes: &[u8]) -> Result<Vec<PathBuf>> {
    ensure!(bytes.len() <= MAX_TEXT_UTF16_BYTES);
    let mut paths = Vec::new();
    for line in std::str::from_utf8(bytes)?.lines() {
        let uri = line.as_bytes();
        ensure!(
            paths.len() < MAX_FILES
                && uri.starts_with(b"file:///")
                && uri.iter().all(u8::is_ascii_graphic)
                && !line.contains(['#', '?'])
                && !uri.windows(3).any(|s| s.eq_ignore_ascii_case(b"%2f"))
        );
        paths.push(crate::clipboard::uri_path(uri).context("invalid Work file URI")?);
    }
    validate(&paths)?;
    Ok(paths)
}

/// The worker can inspect the private bind mount. The supervisor cannot, and
/// independently opens the corresponding real file under its own share pin.
pub(in crate::workstation) fn verify_files(paths: &[PathBuf]) -> Result<()> {
    let base = Path::new(DOCUMENTS);
    let root = crate::user_folder::open_directory(base)?;
    for path in paths {
        document(&root, base, path)?;
    }
    Ok(())
}

/// Resolve a private clipboard URI against a pin in the caller's own
/// namespace. O_PATH never opens a FIFO, socket or device for I/O.
pub(in crate::workstation::supervisor) fn document(
    root: &std::fs::File,
    base: &Path,
    path: &Path,
) -> Result<std::fs::File> {
    use crate::user_folder::final_path;
    use rustix::fs::{Mode, OFlags, ResolveFlags, openat2};
    use std::{fs::File, os::unix::fs::MetadataExt};
    let relative = path.strip_prefix(DOCUMENTS)?;
    let file = File::from(openat2(
        root,
        relative,
        OFlags::PATH | OFlags::CLOEXEC,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_SYMLINKS | ResolveFlags::NO_XDEV,
    )?);
    let meta = file.metadata()?;
    ensure!(
        meta.is_file()
            && meta.nlink() == 1
            && final_path(&file)?.as_os_str() == base.join(relative).as_os_str()
    );
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_bad_work_file_refuses_the_whole_selection() {
        let valid = PathBuf::from("/home/work/Documents/folder/Grüße #1.txt");
        let data = paths(std::slice::from_ref(&valid)).unwrap();
        assert_eq!(into_paths(data).unwrap(), [valid]);
        for bad in [
            "file://elsewhere/home/work/Documents/a",
            "file:///home/work/Documents-old/a",
            "file:///home/work/Documents/../a",
            "file:///home/work/Documents/b//a",
            "file:///home/work/Documents/b%2Fa",
            "file:///home/work/Documents/b%ZZ",
            "file:///home/work/Documents/b%00",
            "file:///home/work/Documents/b#fragment",
            "file:///home/work/Documents/a",
        ] {
            let mixed = format!("file:///home/work/Documents/a\r\n{bad}\r\n");
            assert!(decode(mixed.as_bytes()).is_err());
        }
    }
}
