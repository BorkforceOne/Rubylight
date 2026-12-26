//! Watch Darwin's routing socket and coalesce address changes for mDNS.
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use socket2::Socket;
use std::{
    io::{self, Read},
    os::unix::net::UnixStream,
    time::{Duration, Instant},
};

pub struct InterfaceChanges {
    stop: UnixStream,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl InterfaceChanges {
    pub fn register(
        changed: impl Fn() + Send + 'static,
        quiet: impl Fn() + Send + 'static,
    ) -> Option<Self> {
        let socket = Socket::new(libc::PF_ROUTE.into(), libc::SOCK_RAW.into(), None).ok()?;
        socket.set_nonblocking(true).ok()?;
        let (stop, stopped) = UnixStream::pair().ok()?;
        let worker = std::thread::Builder::new()
            .name("interface-watch".into())
            .spawn(move || watch(socket, stopped, changed, quiet))
            .ok()?;
        Some(Self {
            stop,
            worker: Some(worker),
        })
    }
}

fn watch(mut socket: Socket, stop: UnixStream, changed: impl Fn(), quiet: impl Fn()) {
    let mut deadline: Option<Instant> = None;
    let mut buffer = [0u8; 2048];
    loop {
        let mut fds = [
            PollFd::new(&stop, PollFlags::IN),
            PollFd::new(&socket, PollFlags::IN),
        ];
        let timeout = deadline
            .and_then(|end| Timespec::try_from(end.saturating_duration_since(Instant::now())).ok());
        match poll(&mut fds, timeout.as_ref()) {
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return,
            Ok(_) if !fds[0].revents().is_empty() => return,
            _ => {}
        }
        if deadline.is_some_and(|end| end <= Instant::now()) {
            deadline = None;
            quiet();
        }
        if fds[1].revents().is_empty() {
            continue;
        }
        // Every route message has a four-byte prefix ending in the type.
        // A receive overrun means we may have missed a change.
        match socket.read(&mut buffer) {
            Ok(0) => return,
            Ok(n)
                if n >= 4
                    && matches!(
                        i32::from(buffer[3]),
                        libc::RTM_NEWADDR
                            | libc::RTM_DELADDR
                            | libc::RTM_IFINFO
                            | libc::RTM_IFINFO2
                    ) => {}
            Ok(_) => continue,
            Err(e) if e.raw_os_error() == Some(libc::ENOBUFS) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(_) => return,
        }
        if deadline
            .replace(Instant::now() + Duration::from_secs(2))
            .is_none()
        {
            changed()
        }
    }
}

impl Drop for InterfaceChanges {
    fn drop(&mut self) {
        let _ = self.stop.shutdown(std::net::Shutdown::Both);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
