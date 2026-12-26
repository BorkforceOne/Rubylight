//! Starting one program with `posix_spawn`, in a login session of its own.
//!
//! Never `fork`: its handlers run in the child, and Apple's own abort there when another thread
//! was just setting up the library, so now and then a program would die before it started.
//! `posix_spawn` runs none, and closes every descriptor it was not told to keep in the same step.
use std::{
    ffi::{CString, OsStr, OsString},
    io::{Error, Result},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::ffi::OsStrExt,
    },
    path::Path,
    ptr,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

/// `POSIX_SPAWN_SETSID` of `sys/spawn.h`, which the libc crate lacks.
const SETSID: libc::c_int = 0x0400;
unsafe extern "C" {
    // The names without `_np` are newer than the oldest macOS this host runs on.
    fn posix_spawn_file_actions_addchdir_np(
        actions: *mut libc::posix_spawn_file_actions_t,
        path: *const libc::c_char,
    ) -> libc::c_int;
    fn posix_spawn_file_actions_addinherit_np(
        actions: *mut libc::posix_spawn_file_actions_t,
        fd: libc::c_int,
    ) -> libc::c_int;
}

/// What a program gets as its standard input, output or error.
pub(super) enum Stream {
    Null,
    /// This process's own.
    Inherit,
    Pipe(OwnedFd),
}

pub(super) struct Launch<'a> {
    /// A name without a slash is looked for in this process's `PATH`.
    pub program: &'a Path,
    pub arguments: &'a [OsString],
    pub directory: Option<&'a Path>,
    pub environment: Vec<(OsString, OsString)>,
    pub streams: [Stream; 3],
}

/// A started program. Its id stays its own until [`Child::try_wait`] collected the status.
pub(super) struct Child {
    pub pid: u32,
    status: Mutex<Option<u32>>,
}

/// A pipe whose ends other programs do not inherit: the end to read, then the end to write.
pub(super) fn pipe() -> Result<(OwnedFd, OwnedFd)> {
    let mut ends = [0; 2];
    // SAFETY: pipe fills both live slots, and each new descriptor is owned once.
    let (read, write) = unsafe {
        if libc::pipe(ends.as_mut_ptr()) != 0 {
            return Err(Error::last_os_error());
        }
        (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1]))
    };
    // Above the standard streams, so that setting up one cannot replace another.
    let above = |end: OwnedFd| {
        // SAFETY: the descriptor is open, and the new one is owned once.
        unsafe {
            match libc::fcntl(end.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3) {
                fd if fd < 0 => Err(Error::last_os_error()),
                fd => Ok(OwnedFd::from_raw_fd(fd)),
            }
        }
    };
    Ok((above(read)?, above(write)?))
}

fn check(code: libc::c_int) -> Result<()> {
    match code {
        0 => Ok(()),
        code => Err(Error::from_raw_os_error(code)),
    }
}
fn text(value: &OsStr) -> Result<CString> {
    Ok(CString::new(value.as_bytes())?)
}
fn pointers(texts: &[CString]) -> Vec<*mut libc::c_char> {
    texts
        .iter()
        .map(|text| text.as_ptr().cast_mut())
        .chain([ptr::null_mut()])
        .collect()
}

struct Actions(libc::posix_spawn_file_actions_t);
impl Actions {
    fn new() -> Result<Self> {
        let mut actions = ptr::null_mut();
        // SAFETY: the out-pointer is a live local.
        check(unsafe { libc::posix_spawn_file_actions_init(&mut actions) })?;
        Ok(Self(actions))
    }
    fn stream(&mut self, stream: &Stream, target: RawFd) -> Result<()> {
        // SAFETY: fcntl takes a plain number.
        let open = unsafe { libc::fcntl(target, libc::F_GETFD) } >= 0;
        // SAFETY: the actions are initialized, and they copy the path.
        check(unsafe {
            match stream {
                Stream::Pipe(end) => {
                    libc::posix_spawn_file_actions_adddup2(&mut self.0, end.as_raw_fd(), target)
                }
                Stream::Inherit if open => {
                    posix_spawn_file_actions_addinherit_np(&mut self.0, target)
                }
                Stream::Inherit | Stream::Null => libc::posix_spawn_file_actions_addopen(
                    &mut self.0,
                    target,
                    c"/dev/null".as_ptr(),
                    libc::O_RDWR,
                    0,
                ),
            }
        })
    }
}
impl Drop for Actions {
    fn drop(&mut self) {
        // SAFETY: initialized in `new` and destroyed once.
        unsafe { libc::posix_spawn_file_actions_destroy(&mut self.0) };
    }
}

struct Attributes(libc::posix_spawnattr_t);
impl Attributes {
    /// A session of its own, no signal blocked, `SIGPIPE` as usual (Rust ignores it), and no
    /// descriptor that the actions do not name.
    fn new() -> Result<Self> {
        let mut attributes = ptr::null_mut();
        // SAFETY: the out-pointer is a live local.
        check(unsafe { libc::posix_spawnattr_init(&mut attributes) })?;
        let mut made = Self(attributes);
        let flags = libc::POSIX_SPAWN_SETSIGDEF
            | libc::POSIX_SPAWN_SETSIGMASK
            | libc::POSIX_SPAWN_CLOEXEC_DEFAULT
            | SETSID;
        // SAFETY: the attributes are initialized, and the signal sets are live and copied.
        unsafe {
            let mut signals: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut signals);
            check(libc::posix_spawnattr_setsigmask(&mut made.0, &signals))?;
            libc::sigaddset(&mut signals, libc::SIGPIPE);
            check(libc::posix_spawnattr_setsigdefault(&mut made.0, &signals))?;
            check(libc::posix_spawnattr_setflags(
                &mut made.0,
                flags as libc::c_short,
            ))?;
        }
        Ok(made)
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: initialized in `new` and destroyed once.
        unsafe { libc::posix_spawnattr_destroy(&mut self.0) };
    }
}

impl Launch<'_> {
    pub fn start(self) -> Result<Child> {
        let program = text(self.program.as_os_str())?;
        let mut arguments = vec![program.clone()];
        for argument in self.arguments {
            arguments.push(text(argument)?);
        }
        let mut environment = vec![];
        for (name, value) in &self.environment {
            let mut entry = name.clone();
            entry.push("=");
            entry.push(value);
            environment.push(text(&entry)?);
        }
        let attributes = Attributes::new()?;
        let mut actions = Actions::new()?;
        if let Some(directory) = self.directory {
            let directory = text(directory.as_os_str())?;
            // SAFETY: the actions are initialized and copy the path.
            check(unsafe {
                posix_spawn_file_actions_addchdir_np(&mut actions.0, directory.as_ptr())
            })?;
        }
        for (target, stream) in self.streams.iter().enumerate() {
            actions.stream(stream, target as RawFd)?;
        }
        let mut pid = 0;
        // SAFETY: the texts outlive the call, both lists end with a null pointer, and the actions
        // and attributes are initialized.
        check(unsafe {
            libc::posix_spawnp(
                &mut pid,
                program.as_ptr(),
                &actions.0,
                &attributes.0,
                pointers(&arguments).as_ptr(),
                pointers(&environment).as_ptr(),
            )
        })?;
        Ok(Child {
            pid: pid as u32,
            status: Mutex::new(None),
        })
    }
}

/// The exit code of a program whose own went to somebody else.
const COLLECTED_ELSEWHERE: u32 = 255;

impl Child {
    /// The exit code once the program ended, 128 and the signal's number when one ended it.
    pub fn try_wait(&self) -> Result<Option<u32>> {
        // Held over the wait: nobody may use the id between the kernel's answer and the note.
        let mut known = self.status.lock().unwrap_or_else(PoisonError::into_inner);
        while known.is_none() {
            let mut status = 0;
            // SAFETY: the out-pointer is a live local, and the id is a child nobody waited for.
            match unsafe { libc::waitpid(self.pid as libc::pid_t, &mut status, libc::WNOHANG) } {
                0 => break,
                -1 => {
                    let error = Error::last_os_error();
                    match error.raw_os_error() {
                        Some(libc::EINTR) => {}
                        // Collected elsewhere, so the id may be another program's. Noted as
                        // ended, or a later call would wait for, or kill, that one.
                        Some(libc::ECHILD) => *known = Some(COLLECTED_ELSEWHERE),
                        _ => return Err(error),
                    }
                }
                _ if libc::WIFSIGNALED(status) => {
                    *known = Some(128 + libc::WTERMSIG(status) as u32);
                }
                _ => *known = Some(libc::WEXITSTATUS(status) as u32),
            }
        }
        Ok(*known)
    }
    /// End the program at once and collect its status. Nothing is sent once that was collected:
    /// the id may be another's by then.
    pub fn end(&self) {
        {
            let known = self.status.lock().unwrap_or_else(PoisonError::into_inner);
            if known.is_none() {
                // SAFETY: kill takes no pointers, and the id is still this child's.
                unsafe { libc::kill(self.pid as libc::pid_t, libc::SIGKILL) };
            }
        }
        let end = Instant::now() + Duration::from_secs(2);
        while matches!(self.try_wait(), Ok(None)) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
