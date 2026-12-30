//! Private, bounded local IPC for owned user-session helpers: a local socket in the host's
//! runtime folder, whose peer is checked by the kernel's credentials. macOS has no local socket
//! that keeps messages apart, so each goes out behind its length.
use anyhow::{Context, Result, bail, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{Error, ErrorKind},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::ffi::OsStrExt,
    },
    path::PathBuf,
    sync::{Mutex, OnceLock, PoisonError},
};

pub const MESSAGE_LIMIT: usize = 4096;
const HEAD: usize = size_of::<u32>();

struct Listener {
    fd: OwnedFd,
    path: PathBuf,
}
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}
struct Peer {
    fd: OwnedFd,
    pid: u32,
    uid: u32,
    /// What arrived and was not asked for yet.
    received: Mutex<Vec<u8>>,
}
pub struct Pipe {
    listener: Option<Listener>,
    peer: OnceLock<Peer>,
}

fn new_socket() -> Result<OwnedFd> {
    // SAFETY: a new descriptor owned once.
    unsafe {
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0);
        ensure!(fd >= 0, "create helper socket: {}", Error::last_os_error());
        prepare(OwnedFd::from_raw_fd(fd))
    }
}
/// Closed in programs this one starts, never waited for, and no signal when the peer is gone.
/// Room for a whole message is what makes a socket ready to send, so none is sent in part.
fn prepare(fd: OwnedFd) -> Result<OwnedFd> {
    let option = |name, value: i32| {
        // SAFETY: the value is live and passed with its size.
        unsafe {
            libc::setsockopt(
                fd.as_raw_fd(),
                libc::SOL_SOCKET,
                name,
                (&raw const value).cast(),
                size_of_val(&value) as u32,
            ) == 0
        }
    };
    let room = 16 * (MESSAGE_LIMIT + HEAD) as i32;
    // SAFETY: the descriptor is open and the flags are plain numbers.
    let set = unsafe {
        libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) == 0
            && libc::fcntl(fd.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) == 0
    } && option(libc::SO_NOSIGPIPE, 1)
        && option(libc::SO_SNDBUF, room)
        && option(libc::SO_RCVBUF, room)
        && option(libc::SO_SNDLOWAT, (MESSAGE_LIMIT + HEAD) as i32);
    ensure!(set, "prepare helper socket: {}", Error::last_os_error());
    Ok(fd)
}
fn address(path: &std::path::Path) -> Result<libc::sockaddr_un> {
    // SAFETY: an all-zero sockaddr_un is valid.
    let mut address: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    address.sun_family = libc::AF_UNIX as u8;
    let bytes = path.as_os_str().as_bytes();
    ensure!(
        bytes.len() < address.sun_path.len(),
        "the helper socket path is too long"
    );
    for (to, from) in address.sun_path.iter_mut().zip(bytes) {
        *to = *from as libc::c_char;
    }
    Ok(address)
}
/// The process and user at the other end, which the kernel knows. Asked once: it forgets them when
/// the peer leaves.
fn identify(fd: OwnedFd) -> Result<Peer> {
    let (mut pid, mut uid, mut gid) = (0i32, u32::MAX, u32::MAX);
    let mut size = size_of_val(&pid) as u32;
    // SAFETY: the out-pointers are live, and the option's has the size passed.
    let known = unsafe {
        libc::getsockopt(
            fd.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&raw mut pid).cast(),
            &mut size,
        ) == 0
            && libc::getpeereid(fd.as_raw_fd(), &mut uid, &mut gid) == 0
    };
    ensure!(known, "read helper identity: {}", Error::last_os_error());
    Ok(Peer {
        fd,
        pid: u32::try_from(pid)?,
        uid,
        received: Mutex::default(),
    })
}
/// The socket's file. A path may have 103 bytes, which the name itself would pass, so the file is
/// called after its digest.
fn path(name: &str) -> Result<PathBuf> {
    let file = name.trim_start_matches(r"\\.\pipe\");
    ensure!(
        !file.is_empty()
            && !file.starts_with('.')
            && file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
        "invalid helper pipe name"
    );
    let digest = <sha2::Sha256 as sha2::Digest>::digest(file.as_bytes());
    let short: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    Ok(crate::runtime_dir()?.join(short))
}

impl Pipe {
    pub fn server(prefix: &str) -> Result<(Self, String)> {
        let name = format!("{prefix}{}", uuid::Uuid::new_v4().simple());
        let path = path(&name)?;
        let fd = new_socket()?;
        let address = address(&path)?;
        // SAFETY: the address is live and passed with its size.
        let bound = unsafe {
            libc::bind(
                fd.as_raw_fd(),
                (&raw const address).cast(),
                size_of_val(&address) as u32,
            ) == 0
                && libc::listen(fd.as_raw_fd(), 1) == 0
        };
        ensure!(bound, "create helper pipe: {}", Error::last_os_error());
        Ok((
            Self {
                listener: Some(Listener { fd, path }),
                peer: OnceLock::new(),
            },
            name,
        ))
    }
    pub fn client(name: &str, parent: u32, prefix: &str) -> Result<Self> {
        ensure!(
            name.starts_with(prefix) && name.len() < 128 && !name.contains('\0'),
            "invalid helper pipe name"
        );
        let fd = new_socket()?;
        let address = address(&path(name)?)?;
        // SAFETY: the address is live and passed with its size.
        let result = unsafe {
            libc::connect(
                fd.as_raw_fd(),
                (&raw const address).cast(),
                size_of_val(&address) as u32,
            )
        };
        ensure!(result == 0, "open helper pipe: {}", Error::last_os_error());
        let peer = identify(fd)?;
        ensure!(
            peer.pid == parent && parent != 0,
            "helper pipe server identity mismatch"
        );
        Ok(Self {
            listener: None,
            peer: peer.into(),
        })
    }
    pub fn connected(&self, expected_pid: u32) -> Result<bool> {
        Ok(self
            .accept_checked(|pid| Ok(pid == expected_pid))?
            .is_some())
    }
    /// Accepts a local peer. The caller verifies the PID the kernel names before any of the
    /// peer's data is read; another user is refused here.
    pub fn accept_checked(&self, verify: impl FnOnce(u32) -> Result<bool>) -> Result<Option<u32>> {
        if self.peer.get().is_none() {
            let listener = self.listener.as_ref().context("not a helper pipe server")?;
            // SAFETY: a new descriptor owned once.
            let fd = unsafe {
                let fd = libc::accept(
                    listener.fd.as_raw_fd(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if fd < 0 {
                    let error = Error::last_os_error();
                    if error.kind() == ErrorKind::WouldBlock {
                        return Ok(None);
                    }
                    return Err(error.into());
                }
                OwnedFd::from_raw_fd(fd)
            };
            let _ = self.peer.set(identify(prepare(fd)?)?);
        }
        let peer = self.peer()?;
        // SAFETY: geteuid has no preconditions.
        let own = unsafe { libc::geteuid() };
        ensure!(
            peer.pid > 0 && (peer.uid == own || own == 0) && verify(peer.pid)?,
            "helper pipe client identity mismatch"
        );
        Ok(Some(peer.pid))
    }
    fn peer(&self) -> Result<&Peer> {
        self.peer.get().context("no helper connected")
    }
    pub fn send(&self, message: &impl Serialize) -> Result<()> {
        self.send_bytes(&serde_json::to_vec(message)?)
    }
    /// Sends one message, or fails at once when the peer stalls or exited.
    pub fn send_bytes(&self, bytes: &[u8]) -> Result<()> {
        ensure!(
            bytes.len() <= MESSAGE_LIMIT,
            "helper message exceeds its bound"
        );
        let mut frame = Vec::with_capacity(HEAD + bytes.len());
        frame.extend((bytes.len() as u32).to_le_bytes());
        frame.extend(bytes);
        let fd = self.peer()?.fd.as_raw_fd();
        // SAFETY: the buffer is live and passed with its length.
        let sent = unsafe { libc::send(fd, frame.as_ptr().cast(), frame.len(), 0) };
        if sent < 0 {
            let error = Error::last_os_error();
            ensure!(error.kind() != ErrorKind::WouldBlock, "helper pipe is full");
            return Err(error.into());
        }
        if sent as usize != frame.len() {
            // The peer would read the next message as the rest of this one.
            // SAFETY: the descriptor is open.
            unsafe { libc::shutdown(fd, libc::SHUT_RDWR) };
            bail!("helper pipe is full");
        }
        Ok(())
    }
    pub fn receive<T: DeserializeOwned>(&self) -> Result<Option<T>> {
        match self.receive_bytes()? {
            Some(bytes) => Ok(Some(serde_json::from_slice(&bytes)?)),
            None => Ok(None),
        }
    }
    pub fn receive_bytes(&self) -> Result<Option<Vec<u8>>> {
        let peer = self.peer()?;
        let mut received = peer.received.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some((head, rest)) = received.split_first_chunk::<HEAD>() {
                let length = u32::from_le_bytes(*head) as usize;
                ensure!(length <= MESSAGE_LIMIT, "oversized helper message");
                if rest.len() >= length {
                    let message = rest[..length].to_vec();
                    received.drain(..HEAD + length);
                    return Ok(Some(message));
                }
            }
            let mut bytes = [0u8; HEAD + MESSAGE_LIMIT];
            // SAFETY: the buffer is live and passed with its length.
            let read = unsafe {
                libc::recv(
                    peer.fd.as_raw_fd(),
                    bytes.as_mut_ptr().cast(),
                    bytes.len(),
                    0,
                )
            };
            if read < 0 {
                let error = Error::last_os_error();
                if error.kind() == ErrorKind::WouldBlock {
                    return Ok(None);
                }
                return Err(error.into());
            }
            ensure!(read > 0, "the helper closed its pipe");
            received.extend(&bytes[..read as usize]);
        }
    }
}

mod work;
pub use work::WorkstationMedia;

#[cfg(test)]
mod tests {
    use super::*;

    /// A program another test starts right now has a copy of the client's end until it runs.
    fn ends(server: &Pipe) -> bool {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < end {
            match server.receive_bytes() {
                Ok(None) => std::thread::yield_now(),
                result => return result.is_err(),
            }
        }
        false
    }

    #[test]
    fn a_peer_is_checked_before_its_messages() {
        let prefix = r"\\.\pipe\Rubylight.Test-";
        let (server, name) = Pipe::server(prefix).unwrap();
        assert!(!server.connected(std::process::id()).unwrap());
        assert!(Pipe::client(&name, 1, prefix).is_err());
        let (server, name) = Pipe::server(prefix).unwrap();
        let client = Pipe::client(&name, std::process::id(), prefix).unwrap();
        assert!(server.connected(std::process::id()).unwrap());
        assert!(server.receive::<u32>().unwrap().is_none());
        client.send(&7u32).unwrap();
        client.send(&8u32).unwrap();
        assert_eq!(server.receive::<u32>().unwrap(), Some(7));
        assert_eq!(server.receive::<u32>().unwrap(), Some(8));
        assert!(client.send_bytes(&[0; MESSAGE_LIMIT + 1]).is_err());
        drop(client);
        assert!(ends(&server));
        assert!(server.connected(1).is_err());
    }

    /// A helper that stopped reading must not hold the host up, and what it reads later is whole.
    #[test]
    fn a_full_pipe_fails_at_once_and_loses_no_part_of_a_message() {
        let prefix = r"\\.\pipe\Rubylight.Test-";
        let (server, name) = Pipe::server(prefix).unwrap();
        let client = Pipe::client(&name, std::process::id(), prefix).unwrap();
        assert!(server.connected(std::process::id()).unwrap());
        let message = |n: usize| vec![n as u8; 1 + n * 977 % MESSAGE_LIMIT];
        let sent = (0..10_000)
            .take_while(|n| client.send_bytes(&message(*n)).is_ok())
            .count();
        assert!((4..10_000).contains(&sent), "{sent}");
        for n in 0..sent {
            assert_eq!(server.receive_bytes().unwrap(), Some(message(n)));
        }
        assert_eq!(server.receive_bytes().unwrap(), None);
        client.send_bytes(b"again").unwrap();
        drop(client);
        assert_eq!(
            server.receive_bytes().unwrap().as_deref(),
            Some(&b"again"[..])
        );
        assert!(ends(&server));
    }
}
