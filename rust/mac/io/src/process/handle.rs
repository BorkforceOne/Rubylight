//! A hold on one process: readable when it exits, and never signalling another that got its id.
//!
//! macOS has no pidfd. A kqueue reports the exit. A signal names the process by its audit token,
//! which holds the kernel's version of the process id, so a reused id is refused by the kernel.
use super::inspect::{Record, record};
use std::{
    io::{Error, Result},
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::LazyLock,
};

#[derive(Debug)]
pub(crate) struct Handle {
    pid: u32,
    unique: u64,
    queue: OwnedFd,
}

/// `audit_token_t`, whose sixth value is the process id and whose eighth is its version.
#[repr(C)]
struct AuditToken([u32; 8]);
type SignalByToken = unsafe extern "C" fn(*mut AuditToken, libc::c_int) -> libc::c_int;

/// Looked up at run time: older systems this host starts on may lack it.
static BY_TOKEN: LazyLock<Option<SignalByToken>> = LazyLock::new(|| {
    // SAFETY: a plain symbol lookup in the libraries already loaded.
    let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"proc_signal_with_audittoken".as_ptr()) };
    // SAFETY: libproc.h declares the symbol with exactly this signature.
    (!found.is_null())
        .then(|| unsafe { std::mem::transmute::<*mut libc::c_void, SignalByToken>(found) })
});

fn queue() -> Result<OwnedFd> {
    // SAFETY: kqueue returns a new descriptor or -1, and it is owned once.
    unsafe {
        let fd = libc::kqueue();
        if fd < 0 {
            return Err(Error::last_os_error());
        }
        Ok(OwnedFd::from_raw_fd(fd))
    }
}
fn add(queue: &OwnedFd, ident: usize, filter: i16, flags: u16, fflags: u32) -> Result<()> {
    let change = libc::kevent {
        ident,
        filter,
        flags: libc::EV_ADD | flags,
        fflags,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    // SAFETY: one live change is passed with its count, and no events are asked for.
    let result = unsafe {
        libc::kevent(
            queue.as_raw_fd(),
            &change,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(Error::last_os_error())
    }
}

impl Handle {
    /// The process that has the id `pid` now.
    pub fn open(pid: u32) -> Result<Self> {
        let queue = queue()?;
        add(&queue, pid as usize, libc::EVFILT_PROC, 0, libc::NOTE_EXIT)?;
        // Read with the exit already watched: an exit from here on shows on the queue.
        let unique = record(pid)
            .ok_or_else(|| Error::from_raw_os_error(libc::ESRCH))?
            .unique;
        Ok(Self { pid, unique, queue })
    }
    /// A child of this process that nobody has waited for, so its id is still its own. One that
    /// ended already gives a handle that is ready.
    pub fn child(pid: u32) -> Result<Self> {
        match Self::open(pid) {
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => {
                let queue = queue()?;
                add(&queue, 1, libc::EVFILT_USER, 0, libc::NOTE_TRIGGER)?;
                Ok(Self {
                    pid,
                    unique: 0,
                    queue,
                })
            }
            result => result,
        }
    }
    /// The kernel's id for this one process, 0 for a child that had ended already.
    pub fn unique(&self) -> u64 {
        self.unique
    }
    /// The process as it is now, or none once it ended.
    pub fn record(&self) -> Option<Record> {
        record(self.pid).filter(|now| now.unique == self.unique)
    }
    pub fn alive(&self) -> bool {
        self.record().is_some()
    }
    pub fn signal(&self, number: i32) -> Result<()> {
        // Starting another program changes the version, so a refusal is looked at again.
        for _ in 0..16 {
            let Some(now) = self.record() else { break };
            let Some(by_token) = *BY_TOKEN else {
                return kill(self.pid, number);
            };
            if number == 0 {
                return kill(self.pid, 0);
            }
            let mut token = AuditToken([0; 8]);
            token.0[5] = self.pid;
            token.0[7] = now.version;
            // SAFETY: the token is live and has the layout of `audit_token_t`.
            match unsafe { by_token(&mut token, number) } {
                0 => return Ok(()),
                libc::ESRCH => {}
                code => return Err(Error::from_raw_os_error(code)),
            }
        }
        Err(Error::from_raw_os_error(libc::ESRCH))
    }
}
fn kill(pid: u32, number: i32) -> Result<()> {
    // SAFETY: kill takes no pointers.
    if unsafe { libc::kill(pid as libc::pid_t, number) } == 0 {
        Ok(())
    } else {
        Err(Error::last_os_error())
    }
}
impl AsRawFd for Handle {
    fn as_raw_fd(&self) -> RawFd {
        self.queue.as_raw_fd()
    }
}
