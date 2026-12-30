//! Select the Darwin service class while a media socket has active flows.
use anyhow::Result;
use std::{
    collections::HashMap,
    io,
    net::{SocketAddr, UdpSocket},
    os::fd::{AsRawFd, RawFd},
    sync::{LazyLock, Mutex, PoisonError},
};

// sys/socket.h maps interactive video and voice to the corresponding Wi-Fi queues.
const SO_NET_SERVICE_TYPE: i32 = 0x1116;
const VIDEO: i32 = 3;
const VOICE: i32 = 4;
static MARKED: LazyLock<Mutex<HashMap<RawFd, usize>>> = LazyLock::new(Mutex::default);
fn mark(fd: RawFd, class: i32) -> io::Result<()> {
    // SAFETY: this socket option consumes an integer synchronously.
    if unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            SO_NET_SERVICE_TYPE,
            (&raw const class).cast(),
            size_of::<i32>() as _,
        )
    } == 0
    {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}
pub fn warm_up_qos() -> bool {
    UdpSocket::bind("127.0.0.1:0")
        .and_then(|socket| mark(socket.as_raw_fd(), VIDEO))
        .is_ok()
}
/// Service class is per socket. The caller keeps the socket open until all flows end.
pub struct QosFlow(RawFd);
impl QosFlow {
    pub fn new(socket: &UdpSocket, peer: SocketAddr, voice: bool) -> Result<Option<Self>> {
        if peer.ip().to_canonical().is_loopback() {
            return Ok(None);
        }
        let fd = socket.as_raw_fd();
        let mut marked = MARKED.lock().unwrap_or_else(PoisonError::into_inner);
        mark(fd, if voice { VOICE } else { VIDEO })?;
        *marked.entry(fd).or_default() += 1;
        Ok(Some(Self(fd)))
    }
}
impl Drop for QosFlow {
    fn drop(&mut self) {
        let mut marked = MARKED.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = marked.get_mut(&self.0) {
            *count -= 1;
            if *count == 0 {
                marked.remove(&self.0);
                let _ = mark(self.0, 0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_last_flow_restores_best_effort() -> Result<()> {
        let socket = UdpSocket::bind("0.0.0.0:0")?;
        let class = || -> io::Result<i32> {
            let mut value = 0i32;
            let mut len = size_of::<i32>() as libc::socklen_t;
            // SAFETY: value and length are live writable integers for this socket option.
            if unsafe {
                libc::getsockopt(
                    socket.as_raw_fd(),
                    libc::SOL_SOCKET,
                    SO_NET_SERVICE_TYPE,
                    (&raw mut value).cast(),
                    &mut len,
                )
            } != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(value)
        };
        let peer = SocketAddr::from(([192, 0, 2, 1], 10000));
        let first = QosFlow::new(&socket, peer, false)?;
        let second = QosFlow::new(&socket, peer, false)?;
        drop(first);
        assert_eq!(class()?, VIDEO);
        drop(second);
        assert_eq!(class()?, 0);
        Ok(())
    }
}
