//! Folders a worker would share with the host.
use crate::{
    shared_folder::SharedFolder,
    user_folder::{UserContext, open_directory},
    workstation::Never,
};
use anyhow::Result;
use std::{
    fs::File,
    path::{Path, PathBuf},
};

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

pub struct Documents(Never);
impl Documents {
    pub fn verify(&self) -> Result<()> {
        match self.0 {}
    }
    pub fn uploads(&self) -> Result<SharedFolder> {
        match self.0 {}
    }
    pub fn host_path(&self, _private: &Path) -> Result<PathBuf> {
        match self.0 {}
    }
    pub fn open_file(&self, _private: &Path) -> Result<File> {
        match self.0 {}
    }
}
