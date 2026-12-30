//! Mesa can abort the process on a VCN reset without returning an error.
//! A note from this boot blocks hardware only for a lost context or a
//! picture that was still unanswered after a second at the last heartbeat.
pub mod messages;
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

static NOTIFY: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
pub(super) fn notify() {
    if let Some(show) = NOTIFY.get() {
        show();
    }
}

pub const WARNING: &str = "encoder_crash_amd";
static HOST: OnceLock<Journal> = OnceLock::new();

struct Journal {
    directory: PathBuf,
    prefix: String,
    boot: Vec<u8>,
    paused: AtomicBool,
    previous: Mutex<HashMap<PathBuf, Option<File>>>,
    nodes: Mutex<HashMap<PathBuf, Weak<Page>>>,
}

// A live owner is different from a missing/unwritable note. Never
// replace another host's lock, even on an explicit retry.
fn locked(path: &Path) -> Result<Option<File>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    file.try_lock()?;
    Ok(Some(file))
}

fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

impl Journal {
    fn open(directory: PathBuf, prefix: String, boot: Vec<u8>) -> Result<Self> {
        ensure!(boot.len() == 36, "invalid boot id");
        let journal = Self {
            directory,
            prefix,
            boot,
            paused: false.into(),
            previous: Mutex::default(),
            nodes: Mutex::default(),
        };
        for entry in fs::read_dir(&journal.directory)? {
            let path = entry?.path();
            if path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix(&journal.prefix))
                .is_some_and(render_node)
            {
                journal.inspect(&path)?;
            }
        }
        Ok(journal)
    }

    fn inspect(&self, path: &Path) -> Result<()> {
        let owner = match locked(path) {
            Ok(Some(file)) => {
                let Some(session) = page::failure(&file, &self.boot) else {
                    return remove(path);
                };
                tracing::error!(?path, %session, "AMD video stopped. Check the kernel log for a VCN ring timeout (vcn_unified_0)");
                Some(file)
            }
            Ok(None) => return Ok(()),
            Err(error)
                if matches!(
                    error.downcast_ref(),
                    Some(std::fs::TryLockError::WouldBlock)
                ) =>
            {
                None
            }
            Err(error) => return Err(error),
        };
        self.previous
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.into(), owner);
        self.paused.store(true, Ordering::Release);
        Ok(())
    }

    fn paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    fn path(&self, node: &str) -> Option<PathBuf> {
        let node = Path::new(node).file_name()?.to_str()?;
        render_node(node).then(|| self.directory.join(format!("{}{node}", self.prefix)))
    }

    fn reason(&self, node: &str) -> Option<&'static str> {
        if !self.paused() {
            return None;
        }
        let path = self.path(node)?;
        self.previous
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&path)
            .map(|file| {
                if file.is_some() {
                    messages::STOPPED
                } else {
                    messages::BUSY
                }
            })
    }

    fn begin(&self, node: &str, name: &str) -> Result<Arc<Recording>> {
        let path = self.path(node).context("missing AMD render node")?;
        let mut nodes = self.nodes.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(reason) = self.reason(node) {
            anyhow::bail!(reason);
        }
        let ours = nodes.contains_key(&path);
        let entry = nodes.entry(path.clone()).or_default();
        let page = if let Some(page) = entry.upgrade() {
            page
        } else {
            let until = std::time::Instant::now() + std::time::Duration::from_millis(50);
            let created = loop {
                match Page::create(&path, &self.boot) {
                    Err(error)
                        if error
                            .downcast_ref::<std::io::Error>()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists) =>
                    {
                        // Weak::upgrade fails as soon as the last strong
                        // reference is gone, before Page::drop unlinks the file.
                        if ours && std::time::Instant::now() < until {
                            std::thread::sleep(std::time::Duration::from_millis(1));
                            continue;
                        }
                        self.inspect(&path)?;
                        if let Some(reason) = self.reason(node) {
                            anyhow::bail!(reason);
                        }
                        break Page::create(&path, &self.boot)?;
                    }
                    result => break result?,
                }
            };
            let page = Arc::new(created);
            *entry = Arc::downgrade(&page);
            page
        };
        Ok(Arc::new(page.begin(name)?))
    }

    fn record(&self, node: &str, name: &str) -> Result<Option<Arc<Recording>>> {
        match self.begin(node, name) {
            Ok(record) => Ok(Some(record)),
            Err(error) => {
                if let Some(reason) = self.reason(node) {
                    notify();
                    anyhow::bail!(reason);
                }
                static WARNED: AtomicBool = AtomicBool::new(false);
                if !WARNED.swap(true, Ordering::Relaxed) {
                    tracing::warn!(%error, "AMD video continues without a recovery note");
                }
                Ok(None)
            }
        }
    }

    fn child_failed(&self, record: &Recording) {
        let (path, file) = record.failed_check();
        self.previous
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path, file);
        self.paused.store(true, Ordering::Release);
    }

    fn retry(&self) -> Result<bool> {
        let mut previous = self.previous.lock().unwrap_or_else(|e| e.into_inner());
        if previous.is_empty() {
            return Ok(false);
        }
        for (path, file) in previous.iter_mut() {
            if file.is_none() {
                *file = locked(path).context(messages::BUSY)?;
            }
            if file.is_some() {
                remove(path)?;
            }
        }
        previous.clear();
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
pub fn initialize(directory: &Path, show: impl Fn() + Send + Sync + 'static) {
    let _ = NOTIFY.set(Box::new(show));
    match open(directory) {
        Ok(journal) => {
            let _ = HOST.set(journal);
        }
        Err(error) => tracing::warn!(%error, "AMD video continues without recovery notes"),
    }
}

pub(crate) fn reason(node: &str) -> Option<&'static str> {
    if super::amd::paused(node) {
        Some(messages::STOPPED)
    } else {
        HOST.get()?.reason(node)
    }
}

/// Do not open an adapter just to answer whether it is paused.
pub fn selected(config: &butterpollo_config::config::Config) -> Option<&'static str> {
    if super::software(config)
        || !super::amd::any_paused() && !HOST.get().is_some_and(Journal::paused)
    {
        return None;
    }
    let node = crate::capture::stream_node(config).ok()?;
    reason(node.to_str()?)
}

/// Retry requires every paused worker to have actually exited. The
/// affected card’s native EIO latch still requires a host restart.
pub fn retry() -> Result<bool> {
    let resumed = super::amd::retry()?;
    Ok(HOST.get().map(Journal::retry).transpose()?.unwrap_or(false) || resumed)
}

pub(super) fn child_check(node: &str) -> Result<Option<Arc<Recording>>> {
    match HOST.get() {
        Some(journal) => journal.record(node, "codec check"),
        None => Ok(None),
    }
}

pub(super) fn child_failed(record: &Recording) {
    if let Some(journal) = HOST.get() {
        journal.child_failed(record);
    }
}

pub(super) fn begin(
    stage: &str,
    settings: &rubylight_linux_encode::Settings,
) -> Result<Option<Arc<Recording>>> {
    let Some(journal) = HOST.get() else {
        return Ok(None);
    };
    journal.record(
        settings.device.as_deref().unwrap_or_default(),
        &format!(
            "{stage} {} {}x{}",
            settings.encoder_name(),
            settings.width,
            settings.height
        ),
    )
}

#[cfg(test)]
mod tests;
