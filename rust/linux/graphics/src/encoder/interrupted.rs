//! Mesa can abort the process on a VCN reset without returning an error.
//! A note from this boot blocks hardware only for a lost context or a
//! picture that was still unanswered after a second at the last heartbeat.
mod page;
use anyhow::{Context, Result, ensure};
use page::Page;
pub(super) use page::Recording;
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, Ordering},
    },
};

pub const WARNING: &str = "encoder_crash_amd";
static HOST: OnceLock<Journal> = OnceLock::new();

struct Journal {
    directory: PathBuf,
    prefix: String,
    boot: Vec<u8>,
    paused: AtomicBool,
    previous: Mutex<Vec<(PathBuf, File)>>,
    nodes: Mutex<HashMap<PathBuf, Weak<Page>>>,
}

impl Journal {
    fn open(directory: PathBuf, prefix: String, boot: Vec<u8>) -> Result<Self> {
        ensure!(boot.len() == 36, "invalid boot id");
        let mut previous = Vec::new();
        for entry in fs::read_dir(&directory)? {
            let path = entry?.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(node) = name.strip_prefix(&prefix) else {
                continue;
            };
            if !render_node(node) {
                continue;
            }
            let file = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&path)?;
            match file.try_lock() {
                Ok(()) => {}
                Err(std::fs::TryLockError::WouldBlock) => continue,
                Err(error) => return Err(error.into()),
            }
            if let Some(session) = page::failure(&file, &boot) {
                tracing::error!(node, %session, "AMD video stopped. Check the kernel log for a VCN ring timeout (vcn_unified_0)");
                previous.push((path, file));
            } else {
                fs::remove_file(path)?;
            }
        }
        Ok(Self {
            directory,
            prefix,
            boot,
            paused: (!previous.is_empty()).into(),
            previous: Mutex::new(previous),
            nodes: Mutex::default(),
        })
    }

    fn paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    fn begin(&self, node: &str, name: &str) -> Result<Arc<Recording>> {
        ensure!(!self.paused(), "AMD video is paused after a driver failure");
        let node = Path::new(node)
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|n| render_node(n))
            .context("missing AMD render node")?;
        let path = self.directory.join(format!("{}{node}", self.prefix));
        let mut nodes = self.nodes.lock().unwrap_or_else(|e| e.into_inner());
        let entry = nodes.entry(path.clone()).or_default();
        let page = if let Some(page) = entry.upgrade() {
            page
        } else {
            // create_new never replaces a second host's note.
            let page = Arc::new(
                Page::create(&path, &self.boot)
                    .context("could not reserve the AMD encoder recovery note")?,
            );
            *entry = Arc::downgrade(&page);
            page
        };
        Ok(Arc::new(page.begin(name)?))
    }

    fn retry(&self) -> Result<bool> {
        let mut previous = self.previous.lock().unwrap_or_else(|e| e.into_inner());
        if !self.paused() {
            return Ok(false);
        }
        while let Some((path, _lock)) = previous.last() {
            fs::remove_file(path)?;
            previous.pop();
        }
        self.paused.store(false, Ordering::Release);
        Ok(true)
    }
}

fn render_node(name: &str) -> bool {
    name.strip_prefix("renderD")
        .is_some_and(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()))
}

fn open(profile: &Path) -> Result<Journal> {
    let directory =
        if std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|dir| Path::new(&dir).is_absolute()) {
            rubylight_linux_io::runtime_dir()?
        } else {
            profile.to_owned()
        };
    let metadata = fs::metadata(profile)?;
    let prefix = format!("amd-video-{}-{}-", metadata.dev(), metadata.ino());
    let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    Journal::open(directory, prefix, boot.trim().as_bytes().to_vec())
}

/// Read the previous host's note before any startup checks or launches.
pub fn initialize(directory: &Path) -> bool {
    match open(directory) {
        Ok(journal) => HOST.get_or_init(|| journal).paused(),
        Err(error) => {
            tracing::error!(%error, "could not read AMD video recovery notes");
            false
        }
    }
}

pub(crate) fn paused() -> bool {
    HOST.get().is_some_and(Journal::paused)
}

/// This does not revoke a native failure latch in the running process.
pub fn retry() -> Option<bool> {
    HOST.get()?
        .retry()
        .map_err(|error| {
            tracing::error!(%error, "could not clear the interrupted AMD encoder");
        })
        .ok()
}

pub(super) fn begin(
    stage: &str,
    settings: &rubylight_linux_encode::Settings,
) -> Result<Option<Arc<Recording>>> {
    HOST.get()
        .map(|journal| {
            journal.begin(
                settings.device.as_deref().unwrap_or_default(),
                &format!(
                    "{stage} {} {}x{}",
                    settings.encoder_name(),
                    settings.width,
                    settings.height
                ),
            )
        })
        .transpose()
}

#[cfg(test)]
mod tests;
