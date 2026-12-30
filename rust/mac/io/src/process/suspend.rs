//! Quick Suspend: stopping and continuing a game's processes by identity.
use super::handle::Handle;
use butterpollo_session::quick_suspend::{self, Resumed};

/// Nobody has measured yet how a Mac keeps a paused game beside a second one, so it is not
/// offered: a missing measurement is never a yes.
pub fn available_memory() -> Option<u64> {
    None
}

/// Why a process could not be suspended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuspendError {
    /// It exited, or its id now belongs to another process.
    Gone,
    /// Another user's process.
    Protected,
    Os(String),
}
impl std::fmt::Display for SuspendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Gone => f.write_str("the process has exited"),
            Self::Protected => f.write_str("the process belongs to another user"),
            Self::Os(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for SuspendError {}

/// Signal the process `pid` started at `started` through a handle that pins it. launchd and
/// the host itself are never touched.
fn send(pid: u32, started: u64, number: i32) -> Result<(), SuspendError> {
    if pid <= 1 || pid == std::process::id() {
        return Err(SuspendError::Gone);
    }
    // Another user's process has no record here, only an owner.
    let handle = Handle::open(pid).map_err(|_| match super::inspect::owner(pid) {
        Some(owner) if owner != super::session::uid() => SuspendError::Protected,
        _ => SuspendError::Gone,
    })?;
    if started == 0 || handle.record().is_none_or(|now| now.started != started) {
        return Err(SuspendError::Gone);
    }
    handle
        .signal(number)
        .map_err(|error| match error.raw_os_error() {
            Some(libc::ESRCH) => SuspendError::Gone,
            Some(libc::EPERM) => SuspendError::Protected,
            _ => SuspendError::Os(format!("could not signal the process: {error}")),
        })
}

/// Whether the process runs as another user, whose processes the host cannot stop.
pub fn protected(pid: u32, started: u64) -> bool {
    matches!(send(pid, started, 0), Err(SuspendError::Protected))
}
/// Whether a process runs as the one created at `started`.
pub fn alive(pid: u32, started: u64) -> bool {
    started != 0 && super::creation_time(pid) == started
}
pub fn suspend(pid: u32, started: u64) -> Result<(), SuspendError> {
    send(pid, started, libc::SIGSTOP)
}
/// Resume the process `pid` created at `started`; one that exited or whose id was reused is left
/// alone.
pub fn resume(pid: u32, started: u64) -> Result<Resumed, String> {
    match send(pid, started, libc::SIGCONT) {
        Ok(()) => Ok(Resumed::Done),
        Err(SuspendError::Gone) => Ok(Resumed::Gone),
        Err(error) => Err(error.to_string()),
    }
}

/// [`resume`] for [`quick_suspend::recover`].
pub struct Thaw;
impl quick_suspend::Thaw for Thaw {
    fn resume(&mut self, pid: u32, started: u64) -> Result<Resumed, String> {
        resume(pid, started)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_suspended_and_resumed_by_identity_only() {
        let mut child = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let pid = child.id();
        let started = super::super::creation_time(pid);
        assert!(alive(pid, started));
        assert_eq!(suspend(pid, started + 1), Err(SuspendError::Gone));
        assert_eq!(resume(pid, started + 1), Ok(Resumed::Gone));
        assert!(!protected(pid, started));
        let settle = |wanted: bool| {
            (0..200).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(5));
                super::super::inspect::record(pid)
                    .is_some_and(|now| (now.status == libc::SSTOP) == wanted)
            })
        };
        suspend(pid, started).unwrap();
        assert!(settle(true));
        assert_eq!(resume(pid, started), Ok(Resumed::Done));
        assert!(settle(false));
        assert_eq!(resume(pid, started), Ok(Resumed::Done));
        let _ = child.kill();
        let _ = child.wait();
        assert_eq!(
            suspend(1, super::super::creation_time(1)),
            Err(SuspendError::Gone)
        );
        assert!(!alive(4, 0));
    }
}
