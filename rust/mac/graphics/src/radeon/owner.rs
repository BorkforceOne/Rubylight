//! Who owns the driver settings' journal: a lock file serializes every load-modify-save of it, and
//! the owner's process id and start time say whether the host that wrote it is still alive.

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    fs::File,
    os::fd::AsRawFd,
    path::{Path, PathBuf},
};

/// The process that last wrote the journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Owner {
    pub pid: u32,
    /// The process start time, so a reused pid is not mistaken for the owner.
    pub started: u64,
}

impl Owner {
    /// This process.
    pub fn current() -> Result<Self> {
        let pid = std::process::id();
        let started = identity(pid)?.context("host identity unavailable")?;
        Ok(Self { pid, started })
    }

    /// Another process that still runs. One that cannot be checked counts as alive.
    pub fn is_other_and_alive(&self) -> bool {
        self.pid != std::process::id()
            && identity(self.pid).map_or(true, |started| started == Some(self.started))
    }
}

/// When a running process started, in 100 ns since 1970; `None` when it has exited, is a zombie,
/// or never existed.
pub fn identity(pid: u32) -> Result<Option<u64>> {
    let Ok(pid) = i32::try_from(pid) else {
        return Ok(None);
    };
    if pid <= 0 {
        return Ok(None);
    }
    // SAFETY: `proc_bsdinfo` is plain data and zero-initialization is valid.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = size_of::<libc::proc_bsdinfo>() as libc::c_int;
    // SAFETY: `info` is live with byte length `size` matching `PROC_PIDTBSDINFO`.
    let read =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    if read <= 0 {
        let err = std::io::Error::last_os_error();
        if matches!(err.raw_os_error(), Some(libc::ESRCH | libc::EINVAL)) {
            return Ok(None);
        }
        return Err(err.into());
    }
    if (read as usize) < size_of::<libc::proc_bsdinfo>() {
        return Ok(None);
    }
    // BSD `SZOMB` (5): exited child not yet reaped.
    if info.pbi_status == 5 {
        return Ok(None);
    }
    let started = info
        .pbi_start_tvsec
        .saturating_mul(10_000_000)
        .saturating_add(info.pbi_start_tvusec.saturating_mul(10));
    Ok(Some(started))
}

thread_local! {
    /// The locks this thread holds, so that it can take one twice.
    static HELD: RefCell<BTreeMap<PathBuf, (File, usize)>> = const { RefCell::new(BTreeMap::new()) };
}

pub struct JournalLock {
    path: PathBuf,
    /// The lock belongs to the thread that took it.
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

impl Drop for JournalLock {
    fn drop(&mut self) {
        HELD.with_borrow_mut(|held| {
            if let Some((_, count)) = held.get_mut(&self.path) {
                *count -= 1;
                if *count == 0 {
                    // Closing the file ends the lock.
                    held.remove(&self.path);
                }
            }
        });
    }
}

/// Take the journal's lock; wait for another thread or process that holds it.
pub fn lock(path: &Path) -> Result<JournalLock> {
    let mut name = path.as_os_str().to_owned();
    name.push(".lock");
    let path = PathBuf::from(name);
    let guard = || JournalLock {
        path: path.clone(),
        _thread: std::marker::PhantomData,
    };
    let again = HELD.with_borrow_mut(|held| held.get_mut(&path).map(|(_, count)| *count += 1));
    if again.is_some() {
        return Ok(guard());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("open {}", path.display()))?;
    loop {
        // SAFETY: an open descriptor and a plain flag value.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
            break;
        }
        let error = std::io::Error::last_os_error();
        ensure!(error.kind() == std::io::ErrorKind::Interrupted, error);
    }
    HELD.with_borrow_mut(|held| held.insert(path.clone(), (file, 1)));
    Ok(guard())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_live_process_with_its_start_time_is_another_owner_but_a_reused_pid_is_not() {
        let mut other = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let started = identity(other.id()).unwrap().unwrap();
        let owner = Owner {
            pid: other.id(),
            started,
        };
        assert!(owner.is_other_and_alive());
        assert!(
            !Owner {
                started: started - 1,
                ..owner
            }
            .is_other_and_alive()
        );
        other.kill().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert!(!owner.is_other_and_alive());
        other.wait().unwrap();
        assert!(!owner.is_other_and_alive());
        assert!(!Owner::current().unwrap().is_other_and_alive());
    }

    #[test]
    fn the_lock_is_reentrant_on_a_thread_and_blocks_another_until_released() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("journal.json");
        let outer = lock(&path).unwrap();
        drop(lock(&path).unwrap());
        let (sender, receiver) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let _lock = lock(&path).unwrap();
            sender.send(()).unwrap();
        });
        assert!(receiver.recv_timeout(Duration::from_millis(100)).is_err());
        drop(outer);
        receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        thread.join().unwrap();
    }
}
