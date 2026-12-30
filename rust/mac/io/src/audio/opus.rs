//! Opus, from the library that comes with the host.
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

#[path = "../../../../core/src/opus.rs"]
mod codec;
pub use codec::{Opus, OpusDecoder};

const NAMES: [&str; 2] = ["libopus.0.dylib", "libopus.dylib"];

/// The library beside the host in `directory`, or in its app bundle's `Contents/Frameworks` when
/// the host is in `Contents/MacOS`.
fn shipped(directory: &Path) -> Option<PathBuf> {
    let bundled = directory
        .parent()
        .filter(|_| directory.ends_with("Contents/MacOS"))
        .map(|contents| contents.join("Frameworks"));
    [Some(directory.to_owned()), bundled]
        .into_iter()
        .flatten()
        .flat_map(|folder| NAMES.map(|name| folder.join(name)))
        // A relative path would let the working directory supply the codec.
        .find(|path| path.is_absolute() && path.is_file())
}
/// Homebrew's library, for a host run from a source tree. A shipped host brings its own.
fn development() -> Option<PathBuf> {
    ["/opt/homebrew/lib", "/usr/local/lib"]
        .into_iter()
        .flat_map(|folder| NAMES.map(|name| Path::new(folder).join(name)))
        .find(|path| path.is_file())
}
fn open_opus(directory: &Path) -> Result<libloading::Library> {
    let path = shipped(directory)
        .or_else(development)
        .context("Opus needs libopus.0.dylib next to the host")?;
    // SAFETY: libopus runs no code when it is loaded.
    unsafe { libloading::Library::new(&path) }
        .with_context(|| format!("loading {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hosts_own_library_is_preferred() {
        let root = tempfile::tempdir().unwrap();
        let host = root.path().join("Rubylight.app/Contents/MacOS");
        let frameworks = root.path().join("Rubylight.app/Contents/Frameworks");
        std::fs::create_dir_all(&host).unwrap();
        std::fs::create_dir_all(&frameworks).unwrap();
        assert_eq!(shipped(&host), None);
        let bundled = frameworks.join("libopus.0.dylib");
        std::fs::write(&bundled, "").unwrap();
        assert_eq!(shipped(&host), Some(bundled));
        // Only a bundle's own folder counts, not whatever is beside a plain folder.
        std::fs::create_dir(root.path().join("bin")).unwrap();
        std::fs::create_dir(root.path().join("Frameworks")).unwrap();
        std::fs::write(root.path().join("Frameworks/libopus.0.dylib"), "").unwrap();
        assert_eq!(shipped(&root.path().join("bin")), None);
        let beside = host.join("libopus.dylib");
        std::fs::write(&beside, "").unwrap();
        assert_eq!(shipped(&host), Some(beside));
        // It is this one that is loaded: an empty file is no library.
        assert!(Opus::new(&host, 2, false).is_err());
    }
}
