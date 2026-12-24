//! Queue and feedback wakeups. The worker reuses its poll array and drains
//! eventfd counters only after waking, before checking the queues again.
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    time::Duration,
};

pub(super) type WaitSource = libc::pollfd;
pub(super) struct Signal(OwnedFd);

impl Signal {
    pub(super) fn new() -> io::Result<Self> {
        // SAFETY: eventfd takes no pointers and returns a fresh descriptor on success.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: this is the only owner of the newly created eventfd.
        Ok(Self(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    pub(super) fn source(&self) -> WaitSource {
        libc::pollfd {
            fd: self.0.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        }
    }

    pub(super) fn set(&self) -> io::Result<()> {
        // SAFETY: the descriptor is an open eventfd for the duration of this call.
        event_op(|| unsafe { libc::eventfd_write(self.0.as_raw_fd(), 1) })
    }

    pub(super) fn reset(&self) -> io::Result<()> {
        drain(self.0.as_raw_fd())
    }
}

fn drain(fd: libc::c_int) -> io::Result<()> {
    let mut count = 0;
    // SAFETY: count is a writable eventfd_t, and the worker retains the event while waiting.
    event_op(|| unsafe { libc::eventfd_read(fd, &mut count) })
}

fn event_op(mut op: impl FnMut() -> libc::c_int) -> io::Result<()> {
    while op() < 0 {
        let error = io::Error::last_os_error();
        match error.kind() {
            io::ErrorKind::Interrupted => continue,
            // A full counter is already signalled, an empty one already clear.
            io::ErrorKind::WouldBlock => return Ok(()),
            _ => return Err(error),
        }
    }
    Ok(())
}

/// Also used by the virtual driver, which handles its device descriptors itself.
pub(super) fn poll(sources: &mut [WaitSource], timeout: Option<Duration>) -> io::Result<bool> {
    let limit = timeout.map(|d| libc::timespec {
        tv_sec: d.as_secs().try_into().unwrap_or(libc::time_t::MAX),
        tv_nsec: d.subsec_nanos().into(),
    });
    let limit = limit.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: the array and optional timespec are live, and the signal mask is unchanged.
    let ready = unsafe {
        libc::ppoll(
            sources.as_mut_ptr(),
            sources.len() as _,
            limit,
            std::ptr::null(),
        )
    };
    if ready < 0 {
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
    Ok(ready > 0)
}

pub(super) fn wait(sources: &mut [WaitSource], timeout: Option<Duration>) -> io::Result<()> {
    if poll(sources, timeout)? {
        for source in sources.iter().filter(|s| s.revents != 0) {
            drain(source.fd)?;
        }
    }
    Ok(())
}
