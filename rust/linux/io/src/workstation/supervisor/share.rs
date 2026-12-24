//! A verified Linux directory descriptor anchors access to a workstation share.
use super::service::bulk;
use crate::shared_folder::SharedFolder;
use crate::user_folder::{UserContext, open_directory};
use anyhow::Result;
use std::{
    fs::File,
    os::{fd::AsRawFd, unix::fs::MetadataExt},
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

/// Keep the same directory descriptor that Bubblewrap mounted. Never infer
/// a host path from a client path or use a replacement directory.
pub struct Documents {
    directory: File,
    path: PathBuf,
}
impl Documents {
    pub(super) fn pin(directory: File, path: PathBuf) -> Result<Self> {
        let docs = Self { directory, path };
        docs.verify()?;
        Ok(docs)
    }
    pub fn verify(&self) -> Result<()> {
        let home = open_directory(&self.path)?.metadata()?;
        let pin = self.directory.metadata()?;
        anyhow::ensure!(
            (home.dev(), home.ino()) == (pin.dev(), pin.ino())
                && home.uid() == rustix::process::geteuid().as_raw()
                && home.mode() & 0o077 == 0,
            "Work Documents changed"
        );
        Ok(())
    }
    pub fn uploads(&self) -> Result<SharedFolder> {
        self.verify()?;
        let root = SharedFolder::from_directory(self.directory.try_clone()?)?;
        anyhow::ensure!(root.root() == self.path);
        Ok(root)
    }
    pub fn host_path(&self, private: &Path) -> Result<PathBuf> {
        Ok(self.path.join(private.strip_prefix(bulk::DOCUMENTS)?))
    }
    pub fn open_file(&self, private: &Path) -> Result<File> {
        self.verify()?;
        let pin = bulk::document(&self.directory, &self.path, private)?;
        // Open the inspected regular inode, not a path another app could replace.
        let file = File::open(format!("/proc/self/fd/{}", pin.as_raw_fd()))?;
        regular(&file)?;
        anyhow::ensure!(file.metadata()?.nlink() == 1);
        Ok(file)
    }
}

/// Keep unfinished transfers private and automatically discard them on crash.
pub fn staging(profile: &File) -> Result<File> {
    Ok(tempfile::tempfile_in(format!(
        "/proc/self/fd/{}",
        profile.as_raw_fd()
    ))?)
}
