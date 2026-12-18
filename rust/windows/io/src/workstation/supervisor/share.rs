//! Hold the entire approved directory chain against replacement for Work I/O.
//! Open as the signed-in user and reject all reparse tags, including junctions.
use crate::user_folder::{as_user, final_path, same_name, verbatim};
use anyhow::{Result, ensure};
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    os::windows::{
        ffi::OsStringExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
};
use windows::Win32::Storage::FileSystem::*;

pub fn directories(path: &Path) -> Result<Vec<File>> {
    ensure!(path.is_absolute());
    as_user(|| pin_directories(path))?
}

pub(super) fn pin_directories(path: &Path) -> Result<Vec<File>> {
    ensure!(path.is_absolute());
    let mut pins = Vec::new();
    let ancestors = path.ancestors().collect::<Vec<_>>();
    for dir in ancestors.into_iter().rev() {
        let pin = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(dir)?;
        let info = pin.metadata()?;
        ensure!(info.is_dir() && info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0);
        let expected = OsString::from_wide(&verbatim(dir)?);
        ensure!(same_name(&final_path(&pin)?, &expected));
        pins.push(pin);
    }
    Ok(pins)
}

/// Match whole components using Windows ordinal casing. The caller still
/// validates the remainder and opens it under the configured root.
pub fn relative_path<'a>(path: &'a Path, root: &Path) -> Option<&'a Path> {
    let mut parts = path.components();
    for component in root.components() {
        if !same_name(parts.next()?.as_os_str(), component.as_os_str()) {
            return None;
        }
    }
    Some(parts.as_path())
}

pub fn regular(file: &File) -> Result<()> {
    let meta = file.metadata()?;
    ensure!(meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0);
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: File owns the live handle and info is an initialized output buffer.
    unsafe {
        GetFileInformationByHandle(crate::user_folder::raw(file), &mut info)?;
    }
    ensure!(info.nNumberOfLinks == 1);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipboard_root_is_ordinal_and_component_bounded() {
        let root = Path::new(r"C:\Work");
        assert_eq!(
            relative_path(Path::new(r"c:\WORK\Test.txt"), root),
            Some(Path::new("Test.txt"))
        );
        assert!(relative_path(Path::new(r"C:\Work2\Test.txt"), root).is_none());
    }
    #[test]
    fn directory_chain_blocks_rename_and_hard_link_sources_are_refused() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let parent = root.join("share");
        let nested = parent.join("nested");
        std::fs::create_dir_all(&nested)?;
        let pins = pin_directories(&nested)?;
        ensure!(std::fs::rename(&parent, root.join("moved")).is_err());
        let target = nested.join("report.txt");
        std::fs::write(&target, b"example")?;
        regular(&File::open(&target)?)?;
        std::fs::hard_link(&target, root.join("other.txt"))?;
        ensure!(regular(&File::open(&target)?).is_err());
        drop(pins);
        std::fs::rename(&parent, root.join("moved"))?;
        Ok(())
    }
}
