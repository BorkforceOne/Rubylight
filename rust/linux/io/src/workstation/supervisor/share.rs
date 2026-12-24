//! A verified Linux directory descriptor anchors access to a workstation share.
use crate::user_folder::{UserContext, open_directory};
use anyhow::Result;
use std::{fs::File, path::Path};

pub fn directories(path: &Path) -> Result<Vec<File>> {
    pin_directories(path)
}
pub fn directories_in(path: &Path, user: &UserContext) -> Result<Vec<File>> {
    user.run(|| pin_directories(path))?
}
pub fn pin_directories(path: &Path) -> Result<Vec<File>> {
    Ok(vec![open_directory(path)?])
}
pub fn relative_path<'a>(path: &'a Path, root: &Path) -> Option<&'a Path> {
    path.strip_prefix(root).ok()
}
pub fn regular(file: &File) -> Result<()> {
    anyhow::ensure!(file.metadata()?.is_file(), "not a regular file");
    Ok(())
}
