//! Private message channels between the host and a Work desktop. Only the
//! bootstrap socket is inherited. Further channels and approved executables
//! travel as file descriptors on that socket, never as paths to reopen.
use anyhow::{Context, Result, ensure};
use butterpollo_session::workstation::{presentation::bridge::Port, provider::ProviderError};
use rustix::{
    event::{PollFd, PollFlags, poll},
    io::Errno,
    net::{
        self, AddressFamily, RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags,
        SendAncillaryBuffer, SendAncillaryMessage, SendFlags, SocketFlags, SocketType, UCred,
    },
};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{IoSlice, IoSliceMut},
    mem::MaybeUninit,
    os::fd::{AsFd, BorrowedFd, OwnedFd},
    time::Instant,
};

pub struct WorkstationMedia(OwnedFd);

const LIMIT: usize = 65536;
const SEND: SendFlags = SendFlags::DONTWAIT.union(SendFlags::NOSIGNAL);

impl AsFd for WorkstationMedia {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl WorkstationMedia {
    pub(crate) fn pair() -> Result<(Self, Self)> {
        let (a, b) = net::socketpair(
            AddressFamily::UNIX,
            SocketType::SEQPACKET,
            SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
            None,
        )?;
        Ok((Self(a), Self(b)))
    }
    pub(crate) fn take(fd: OwnedFd) -> Result<Self> {
        ensure!(
            net::sockopt::socket_type(&fd)? == SocketType::SEQPACKET
                && net::sockopt::socket_domain(&fd)? == AddressFamily::UNIX
        );
        Ok(Self(fd))
    }
    pub(crate) fn stdin() -> Result<Self> {
        let fd = std::io::stdin().as_fd().try_clone_to_owned()?;
        rustix::stdio::dup2_stdin(std::fs::File::open("/dev/null")?)?;
        Self::take(fd)
    }
    pub(crate) fn into_fd(self) -> OwnedFd {
        self.0
    }

    pub(crate) fn wait(&self, events: PollFlags, until: Instant) -> Result<()> {
        loop {
            let time = until
                .checked_duration_since(Instant::now())
                .context("Work helper timed out")?;
            let mut fds = [PollFd::new(self, events)];
            match poll(&mut fds, Some(&time.try_into()?)) {
                Err(Errno::INTR) => continue,
                result => {
                    ensure!(
                        result? == 1 && fds[0].revents().intersects(events),
                        "Work helper disconnected or timed out"
                    );
                    return Ok(());
                }
            }
        }
    }

    pub(crate) fn send(&self, bytes: &[u8], until: Instant) -> Result<()> {
        while !self.write_packet(bytes)? {
            self.wait(PollFlags::OUT, until)?;
        }
        Ok(())
    }
    /// The private request's grant epoch and shared wire message must reach
    /// the worker in one packet. Keep the hot audio path allocation-free.
    pub(crate) fn send_scoped(&self, epoch: u64, bytes: &[u8], until: Instant) -> Result<()> {
        ensure!(!bytes.is_empty() && bytes.len() <= LIMIT - 8);
        let scope = epoch.to_le_bytes();
        let data = [IoSlice::new(&scope), IoSlice::new(bytes)];
        loop {
            match net::sendmsg(self, &data, &mut SendAncillaryBuffer::default(), SEND) {
                Err(Errno::AGAIN) => self.wait(PollFlags::OUT, until)?,
                result => {
                    ensure!(result? == bytes.len() + 8);
                    return Ok(());
                }
            }
        }
    }

    pub(crate) fn receive_into(&self, out: &mut Vec<u8>, until: Instant) -> Result<()> {
        self.receive_up_to(out, LIMIT, until)
    }
    /// Size the reusable buffer for its wire message. Zeroizing audio buffers
    /// wipe spare capacity too, including on an empty playback poll.
    pub(crate) fn receive_up_to(
        &self,
        out: &mut Vec<u8>,
        limit: usize,
        until: Instant,
    ) -> Result<()> {
        while !self.read_packet(out, limit)? {
            self.wait(PollFlags::IN, until)?;
        }
        Ok(())
    }
    pub(crate) fn receive<T: DeserializeOwned>(&self, until: Instant) -> Result<T> {
        let mut bytes = Vec::new();
        self.receive_into(&mut bytes, until)?;
        Ok(serde_json::from_slice(&bytes)?)
    }
    pub(crate) fn write<T: Serialize>(&self, msg: &T, until: Instant) -> Result<()> {
        self.send(&serde_json::to_vec(msg)?, until)
    }
    /// The kernel associates the descriptor and command in one packet. A
    /// rejected operation cannot accidentally provision the following call.
    pub(crate) fn transfer(
        &self,
        msg: &impl Serialize,
        fd: BorrowedFd<'_>,
        until: Instant,
    ) -> Result<()> {
        let bytes = serde_json::to_vec(msg)?;
        ensure!((1..=LIMIT).contains(&bytes.len()));
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let fds = [fd];
        let mut cmsg = SendAncillaryBuffer::new(&mut space);
        ensure!(cmsg.push(SendAncillaryMessage::ScmRights(&fds)));
        loop {
            match net::sendmsg(self, &[IoSlice::new(&bytes)], &mut cmsg, SEND) {
                Err(Errno::AGAIN) => self.wait(PollFlags::OUT, until)?,
                result => {
                    ensure!(result? == bytes.len());
                    return Ok(());
                }
            }
        }
    }
    /// Used only for bootstrap and control. The first message from a new
    /// worker must carry the kernel's credentials in the receiver's namespace.
    pub(crate) fn accept<T: DeserializeOwned>(
        &self,
        until: Instant,
    ) -> Result<(T, Option<OwnedFd>, Option<UCred>)> {
        let mut data = vec![0; LIMIT];
        let mut space =
            [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1), ScmCredentials(1))];
        let mut cmsg = RecvAncillaryBuffer::new(&mut space);
        let received = loop {
            match net::recvmsg(
                self,
                &mut [IoSliceMut::new(&mut data)],
                &mut cmsg,
                RecvFlags::CMSG_CLOEXEC | RecvFlags::DONTWAIT,
            ) {
                Err(Errno::AGAIN) => self.wait(PollFlags::IN, until)?,
                result => break result?,
            }
        };
        ensure!(
            received.bytes > 0
                && !received
                    .flags
                    .intersects(ReturnFlags::TRUNC | ReturnFlags::CTRUNC),
            "invalid Work control packet"
        );
        let (mut file, mut peer) = (None, None);
        for item in cmsg.drain() {
            match item {
                RecvAncillaryMessage::ScmRights(mut fds) if file.is_none() => {
                    file = fds.next();
                    ensure!(file.is_some() && fds.next().is_none());
                }
                RecvAncillaryMessage::ScmCredentials(cred) if peer.is_none() => peer = Some(cred),
                _ => anyhow::bail!("unexpected ancillary data"),
            }
        }
        Ok((serde_json::from_slice(&data[..received.bytes])?, file, peer))
    }
    pub(crate) fn write_packet(&self, bytes: &[u8]) -> Result<bool> {
        ensure!((1..=LIMIT).contains(&bytes.len()));
        match net::send(self, bytes, SEND) {
            Err(Errno::AGAIN) => Ok(false),
            result => {
                ensure!(result? == bytes.len());
                Ok(true)
            }
        }
    }
    pub(crate) fn read_packet(&self, out: &mut Vec<u8>, limit: usize) -> Result<bool> {
        ensure!((1..=LIMIT).contains(&limit));
        out.clear();
        out.reserve(limit);
        match net::recv(
            self,
            rustix::buffer::spare_capacity(out),
            RecvFlags::TRUNC | RecvFlags::DONTWAIT,
        ) {
            Err(Errno::AGAIN) => Ok(false),
            result => {
                let (_, size) = result?;
                ensure!(
                    (1..=limit).contains(&size) && size == out.len(),
                    "closed or oversized Work packet"
                );
                Ok(true)
            }
        }
    }
}

impl Port for WorkstationMedia {
    fn try_send(&mut self, data: &[u8]) -> Result<bool, ProviderError> {
        self.write_packet(data)
            .map_err(|_| ProviderError::Unavailable)
    }
    fn try_receive(&mut self) -> Result<Option<Vec<u8>>, ProviderError> {
        let mut out = Vec::new();
        let received = self
            .read_packet(&mut out, LIMIT)
            .map_err(|_| ProviderError::Unavailable)?;
        Ok(received.then_some(out))
    }
}
