//! One shared page per render node. Each simultaneous encoder has its own
//! pair of counters. Only opening a session writes a label or allocates.
use anyhow::{Result, ensure};
use std::{
    fs::{self, File, OpenOptions},
    os::{
        fd::AsRawFd,
        unix::fs::{FileExt, MetadataExt, OpenOptionsExt},
    },
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Instant,
};

const SLOTS: usize = 64;
const LABEL: usize = 40;
const BOOT: u64 = 4096 - 36;
const LOST: u64 = u64::MAX;

#[repr(C)]
struct Progress {
    submitted: AtomicU64,
    heartbeat: AtomicU64,
}

fn label(index: usize) -> u64 {
    (SLOTS * size_of::<Progress>() + index * LABEL) as u64
}

pub(super) struct Page {
    path: PathBuf,
    file: File,
    start: Instant,
    counters: NonNull<Progress>,
}

// SAFETY: the mapping travels with its file lock and is released on last drop.
unsafe impl Send for Page {}
// SAFETY: only the two atomics per slot are accessed through the shared mapping.
unsafe impl Sync for Page {}

impl Page {
    pub(super) fn create(path: &Path, boot: &[u8]) -> Result<Self> {
        let file = OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .mode(0o600)
            .open(path)?;
        // If locking, writing or mapping fails, leave the name free for a
        // later attempt. Never unlink a different owner's replacement.
        let result = Self::map(&file, boot);
        if result.is_err() {
            remove_ours(path, &file);
        }
        Ok(Self {
            path: path.into(),
            counters: result?,
            file,
            start: Instant::now(),
        })
    }

    fn map(file: &File, boot: &[u8]) -> Result<NonNull<Progress>> {
        file.try_lock()?;
        ensure!(
            file.metadata()?.nlink() == 1,
            "AMD session note was replaced"
        );
        ensure!(boot.len() == 36, "invalid boot id");
        file.set_len(4096)?;
        file.write_all_at(boot, BOOT)?;
        // SAFETY: new, zero-filled file held exclusively for this mapping's
        // lifetime. Only the aligned counters below the labels are mapped.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                label(0) as usize,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(NonNull::new(ptr.cast()).expect("non-null mapping"))
    }

    fn slot(&self, index: usize) -> &Progress {
        assert!(index < SLOTS);
        // SAFETY: the page starts on an aligned address and covers SLOTS
        // pairs of zero-initialized u64s. Its lifetime covers this borrow.
        unsafe { &*self.counters.as_ptr().add(index) }
    }

    pub(super) fn begin(self: &Arc<Self>, name: &str) -> Result<Recording> {
        let mut bytes = [0; LABEL];
        ensure!(name.len() <= LABEL, "AMD session description is too long");
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        for index in 0..SLOTS {
            let slot = self.slot(index);
            if slot
                .heartbeat
                .compare_exchange(0, 1, std::sync::atomic::Ordering::Acquire, Relaxed)
                .is_ok()
            {
                let recording = Recording {
                    page: self.clone(),
                    index,
                };
                self.file.write_all_at(&bytes, label(index))?;
                return Ok(recording);
            }
        }
        anyhow::bail!("all AMD encoder slots are busy")
    }
}

fn remove_ours(path: &Path, file: &File) {
    if let (Ok(own), Ok(now)) = (file.metadata(), fs::symlink_metadata(path))
        && (own.dev(), own.ino()) == (now.dev(), now.ino())
        && let Err(error) = fs::remove_file(path)
    {
        tracing::warn!(%error, "could not clear the AMD session note");
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        let lost = (0..SLOTS).any(|i| self.slot(i).submitted.load(Relaxed) == LOST);
        // SAFETY: the last owner releases exactly the range mmap returned.
        unsafe { libc::munmap(self.counters.as_ptr().cast(), label(0) as usize) };
        if !lost {
            remove_ours(&self.path, &self.file);
        }
    }
}

pub(in crate::encoder) struct Recording {
    page: Arc<Page>,
    index: usize,
}

impl Recording {
    // Keep ownership through an explicit retry, even after the helper
    // has exited and its lease has released the shared page.
    pub(super) fn failed_check(&self) -> (PathBuf, Option<File>) {
        self.finished(true);
        (self.page.path.clone(), self.page.file.try_clone().ok())
    }

    fn millis(&self, at: Instant) -> u64 {
        1 + at.saturating_duration_since(self.page.start).as_millis() as u64
    }

    // VA-API runs one picture at a time. The worker clears its own slot
    // on completion. The session that polls output can keep ticking while
    // the worker is blocked in the driver.
    pub(in crate::encoder) fn submitted(&self, at: Instant) {
        self.page
            .slot(self.index)
            .submitted
            .store(self.millis(at), Relaxed);
    }

    pub(in crate::encoder) fn heartbeat(&self, at: Instant) {
        self.page
            .slot(self.index)
            .heartbeat
            .store(self.millis(at), Relaxed);
    }

    pub(in crate::encoder) fn finished(&self, lost: bool) {
        self.page
            .slot(self.index)
            .submitted
            .store(if lost { LOST } else { 0 }, Relaxed);
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        let slot = self.page.slot(self.index);
        if slot.submitted.load(Relaxed) != LOST {
            slot.submitted.store(0, Relaxed);
            slot.heartbeat
                .store(0, std::sync::atomic::Ordering::Release);
        }
    }
}

/// Read only after taking the previous owner's lock. Use its last
/// heartbeat, never the gap between the abort and this new process.
pub(super) fn failure(file: &File, boot: &[u8]) -> Option<String> {
    let mut previous = [0; 36];
    file.read_exact_at(&mut previous, BOOT).ok()?;
    if previous != boot {
        return None;
    }
    for i in 0..SLOTS {
        let mut bytes = [0; 16];
        file.read_exact_at(&mut bytes, (i * size_of::<Progress>()) as u64)
            .ok()?;
        let sent = u64::from_ne_bytes(bytes[..8].try_into().ok()?);
        let last = u64::from_ne_bytes(bytes[8..].try_into().ok()?);
        if sent == 0 || (sent != LOST && last.saturating_sub(sent) < 1000) {
            continue;
        }
        let mut name = [0; LABEL];
        file.read_exact_at(&mut name, label(i)).ok()?;
        let name = String::from_utf8_lossy(&name);
        let reason = if sent == LOST {
            "lost context"
        } else {
            "unanswered picture"
        };
        return Some(format!("{} ({reason})", name.trim_end_matches('\0')));
    }
    None
}

#[test]
fn an_error_writing_the_note_leaves_the_name_available() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("renderD128");
    assert!(Page::create(&path, &[]).is_err());
    let _next = Page::create(&path, &[1; 36])?;
    Ok(())
}
