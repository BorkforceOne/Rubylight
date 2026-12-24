//! Winsock UDP segmentation, receiving interface, and readiness.
use anyhow::Result;
pub(super) use std::os::windows::io::RawSocket;
use std::{
    io::IoSlice,
    net::{IpAddr, SocketAddr, UdpSocket},
    os::windows::io::AsRawSocket,
    time::Instant,
};
use windows::{
    Win32::{Foundation::*, Networking::WinSock::*, System::Threading::*},
    core::PCWSTR,
};

#[inline]
pub(super) fn raw(socket: &UdpSocket) -> RawSocket {
    socket.as_raw_socket()
}

pub(super) fn disable_connreset(socket: &UdpSocket) -> Result<()> {
    let disabled = 0u32;
    let mut returned = 0;
    // SAFETY: The borrowed socket stays open, `disabled` is the 4-byte input buffer, and the call
    // is synchronous with no output buffer.
    if unsafe {
        WSAIoctl(
            SOCKET(socket.as_raw_socket() as usize),
            SIO_UDP_CONNRESET,
            Some((&disabled as *const u32).cast()),
            4,
            None,
            0,
            &mut returned,
            None,
            None,
        )
    } == SOCKET_ERROR
    {
        // SAFETY: WSAGetLastError only reads this thread's last Winsock error.
        return Err(std::io::Error::from_raw_os_error(unsafe { WSAGetLastError() }.0).into());
    }
    Ok(())
}

pub(super) fn set_dont_fragment(socket: &UdpSocket, enabled: bool) -> Result<()> {
    let raw = SOCKET(socket.as_raw_socket() as usize);
    let value = u32::from(enabled).to_ne_bytes();
    let mut applied = false;
    let mut last = None;
    for (level, option) in [(IPPROTO_IP, IP_DONTFRAGMENT), (IPPROTO_IPV6, IPV6_DONTFRAG)] {
        // SAFETY: the borrowed socket stays open, and the option takes this 4-byte BOOL.
        if unsafe { setsockopt(raw, level.0, option, Some(&value)) } == SOCKET_ERROR {
            // SAFETY: WSAGetLastError only reads this thread's last Winsock error.
            let error = unsafe { WSAGetLastError() };
            // A family the socket does not carry refuses only its own option.
            if !matches!(error, WSAENOPROTOOPT | WSAEINVAL | WSAEPROTONOSUPPORT) {
                return Err(std::io::Error::from_raw_os_error(error.0).into());
            }
            last = Some(error);
        } else {
            applied = true;
        }
    }
    if applied {
        Ok(())
    } else {
        Err(std::io::Error::from_raw_os_error(last.unwrap_or(WSAEINVAL).0).into())
    }
}

pub(super) fn poll_readable<const N: usize>(
    sockets: [RawSocket; N],
    timeout_ms: i32,
) -> std::io::Result<[bool; N]> {
    let mut poll = sockets.map(|socket| WSAPOLLFD {
        fd: SOCKET(socket as usize),
        events: POLLRDNORM,
        revents: WSAPOLL_EVENT_FLAGS(0),
    });
    // SAFETY: `poll` holds N entries and outlives the call; a stale socket only makes
    // WSAPoll fail.
    match unsafe { WSAPoll(poll.as_mut_ptr(), N as u32, timeout_ms) } {
        ready if ready >= 0 => Ok(poll.map(|entry| entry.revents.0 != 0)),
        _ => Err(std::io::Error::from_raw_os_error(
            // SAFETY: WSAGetLastError only reads this thread's last Winsock error.
            unsafe { WSAGetLastError() }.0,
        )),
    }
}
pub(super) fn poll_writable(socket: &UdpSocket, timeout_ms: i32) -> bool {
    let mut poll = [WSAPOLLFD {
        fd: SOCKET(socket.as_raw_socket() as usize),
        events: POLLWRNORM,
        revents: WSAPOLL_EVENT_FLAGS(0),
    }];
    // SAFETY: `poll` is a one-element array that outlives the call, for a socket the borrow keeps
    // open.
    (unsafe { WSAPoll(poll.as_mut_ptr(), 1, timeout_ms) }) > 0
        && poll[0].revents.0 & POLLWRNORM.0 != 0
}

pub(super) struct Receiver {
    receive_message: unsafe extern "system" fn(
        SOCKET,
        *mut WSAMSG,
        *mut u32,
        *mut windows::Win32::System::IO::OVERLAPPED,
        LPWSAOVERLAPPED_COMPLETION_ROUTINE,
    ) -> i32,
}

impl Receiver {
    pub(super) fn new(socket: &UdpSocket) -> std::io::Result<Self> {
        let raw = SOCKET(socket.as_raw_socket() as usize);
        let local = socket.local_addr()?.ip();
        // Windows refuses the option of a family that the socket can't receive (WSAEINVAL). One on
        // a single address, also an IPv4 one written as IPv6, receives only that address's.
        let (ipv4, ipv6) = match (local, local.to_canonical()) {
            (IpAddr::V6(local), IpAddr::V6(_)) => {
                let both = local.is_unspecified() && !socket2::SockRef::from(socket).only_v6()?;
                (both, true)
            }
            _ => (true, false),
        };
        let options = [
            (ipv4, IPPROTO_IP, IP_PKTINFO),
            (ipv6, IPPROTO_IPV6, IPV6_PKTINFO),
        ];
        for (_, level, option) in options.into_iter().filter(|(wanted, ..)| *wanted) {
            // SAFETY: the borrowed socket stays open, and the option takes this 4-byte BOOL.
            if unsafe { setsockopt(raw, level.0, option, Some(&1u32.to_ne_bytes())) }
                == SOCKET_ERROR
            {
                return Err(last_error());
            }
        }
        let mut receive_message: LPFN_WSARECVMSG = None;
        let mut returned = 0;
        // SAFETY: the input is the GUID and the output the function pointer's own storage, both
        // outliving this synchronous call on the open socket.
        if unsafe {
            WSAIoctl(
                raw,
                SIO_GET_EXTENSION_FUNCTION_POINTER,
                Some((&WSAID_WSARECVMSG as *const windows::core::GUID).cast()),
                std::mem::size_of::<windows::core::GUID>() as u32,
                Some((&mut receive_message as *mut LPFN_WSARECVMSG).cast()),
                std::mem::size_of::<LPFN_WSARECVMSG>() as u32,
                &mut returned,
                None,
                None,
            )
        } == SOCKET_ERROR
        {
            return Err(last_error());
        }
        Ok(Self {
            receive_message: receive_message
                .ok_or_else(|| std::io::Error::other("Winsock returned no WSARecvMsg"))?,
        })
    }

    pub(super) fn receive(
        &self,
        socket: &UdpSocket,
        buffer: &mut [u8],
    ) -> std::io::Result<(usize, SocketAddr, Option<IpAddr>)> {
        #[repr(C, align(8))]
        struct Control([u8; 128]);
        let mut control = Control([0; 128]);
        let mut data = WSABUF {
            len: buffer.len().try_into().unwrap_or(u32::MAX),
            buf: windows::core::PSTR(buffer.as_mut_ptr()),
        };
        // SAFETY: WSARecvMsg writes at most `length` bytes of sender address into the storage
        // try_init provides and the length it wrote; `data`, `control` and `message` outlive this
        // synchronous call on the open socket.
        let ((size, flags, control_len), peer) = unsafe {
            socket2::SockAddr::try_init(|storage, length| {
                let mut message = WSAMSG {
                    name: storage.cast(),
                    namelen: *length,
                    lpBuffers: &mut data,
                    dwBufferCount: 1,
                    Control: WSABUF {
                        len: control.0.len() as u32,
                        buf: windows::core::PSTR(control.0.as_mut_ptr()),
                    },
                    dwFlags: 0,
                };
                let mut size = 0;
                if (self.receive_message)(
                    SOCKET(socket.as_raw_socket() as usize),
                    &mut message,
                    &mut size,
                    std::ptr::null_mut(),
                    None,
                ) == SOCKET_ERROR
                {
                    return Err(last_error());
                }
                *length = message.namelen;
                Ok((size as usize, message.dwFlags, message.Control.len as usize))
            })?
        };
        if flags & MSG_PARTIAL != 0 {
            return Err(std::io::Error::from_raw_os_error(WSAEMSGSIZE.0));
        }
        let peer = peer
            .as_socket()
            .ok_or_else(|| std::io::Error::other("a datagram from a non-IP sender"))?;
        let local = local_address(&control.0[..control_len.min(control.0.len())]);
        Ok((size, peer, local))
    }
}
/// The local address Windows sends to `peer` from, by route.
pub(super) fn routed_source(socket: RawSocket, peer: SocketAddr) -> std::io::Result<IpAddr> {
    let peer = socket2::SockAddr::from(peer);
    // SAFETY: Winsock writes at most the storage's length into it, and the
    // input is the peer's own sockaddr, both outliving this synchronous call
    // on the open socket.
    let ((), routed) = unsafe {
        socket2::SockAddr::try_init(|storage, length| {
            let mut returned = 0;
            if WSAIoctl(
                SOCKET(socket as usize),
                SIO_ROUTING_INTERFACE_QUERY,
                Some(peer.as_ptr().cast()),
                peer.len() as u32,
                Some(storage.cast()),
                *length as u32,
                &mut returned,
                None,
                None,
            ) == SOCKET_ERROR
            {
                return Err(last_error());
            }
            *length = returned as _;
            Ok(())
        })
    }?;
    routed
        .as_socket()
        .map(|routed| routed.ip().to_canonical())
        .ok_or_else(|| std::io::Error::other("Windows returned no IP address for the route"))
}

/// WSASendMsg control data: whole messages, each padded to 8 bytes as
/// WSA_CMSG_SPACE pads them.
#[repr(C, align(8))]
pub(super) struct Ancillary {
    pub(super) bytes: [u8; 64],
    pub(super) len: usize,
}
impl Default for Ancillary {
    fn default() -> Self {
        Self {
            bytes: [0; 64],
            len: 0,
        }
    }
}
impl Ancillary {
    pub(super) fn segment(&mut self, size: u32) {
        self.push(IPPROTO_UDP, UDP_SEND_MSG_SIZE, size);
    }

    pub(super) fn push<T: Copy>(&mut self, level: IPPROTO, kind: i32, data: T) {
        let header = std::mem::size_of::<CMSGHDR>();
        let size = header + std::mem::size_of::<T>();
        let end = self.len + size.next_multiple_of(8);
        assert!(end <= self.bytes.len(), "control data too large");
        // SAFETY: the header and `data` end within `bytes` (asserted above), and unaligned writes
        // need no alignment.
        unsafe {
            let at = self.bytes.as_mut_ptr().add(self.len);
            at.cast::<CMSGHDR>().write_unaligned(CMSGHDR {
                cmsg_len: size,
                cmsg_level: level.0,
                cmsg_type: kind,
            });
            at.add(header).cast::<T>().write_unaligned(data);
        }
        self.len = end;
    }
    /// Send from `source`, as Moonlight's ENet does: IP_PKTINFO for IPv4, also
    /// on a dual-stack socket, IPV6_PKTINFO for IPv6.
    pub(super) fn source(&mut self, source: IpAddr) {
        match source.to_canonical() {
            IpAddr::V4(source) => self.push(
                IPPROTO_IP,
                IP_PKTINFO,
                IN_PKTINFO {
                    ipi_addr: IN_ADDR {
                        S_un: IN_ADDR_0 {
                            S_addr: u32::from_ne_bytes(source.octets()),
                        },
                    },
                    ipi_ifindex: 0,
                },
            ),
            IpAddr::V6(source) => self.push(
                IPPROTO_IPV6,
                IPV6_PKTINFO,
                IN6_PKTINFO {
                    ipi6_addr: IN6_ADDR {
                        u: IN6_ADDR_0 {
                            Byte: source.octets(),
                        },
                    },
                    ipi6_ifindex: 0,
                },
            ),
        }
    }
}

/// One WSASendMsg of `buffers` to `peer` with `control`. The error is Winsock's.
pub(super) fn send_message(
    socket: &UdpSocket,
    buffers: &[IoSlice<'_>],
    peer: &socket2::SockAddr,
    control: &Ancillary,
) -> std::result::Result<usize, WSA_ERROR> {
    let message = WSAMSG {
        name: peer.as_ptr().cast_mut().cast(),
        namelen: peer.len(),
        // IoSlice is ABI-compatible with WSABUF. WSASendMsg only reads them.
        lpBuffers: buffers.as_ptr().cast_mut().cast(),
        dwBufferCount: buffers.len() as u32,
        Control: WSABUF {
            len: control.len as u32,
            buf: windows::core::PSTR(control.bytes.as_ptr().cast_mut()),
        },
        dwFlags: 0,
    };
    let mut sent = 0;
    // SAFETY: `message` and all it points to outlive this synchronous call, and dwBufferCount and
    // the control length stay within `buffers` and `control.bytes`.
    let result = unsafe {
        WSASendMsg(
            SOCKET(socket.as_raw_socket() as usize),
            &message,
            0,
            Some(&mut sent),
            None,
            None,
        )
    };
    if result == 0 {
        Ok(sent as usize)
    } else {
        // SAFETY: WSAGetLastError only reads this thread's last Winsock error.
        Err(unsafe { WSAGetLastError() })
    }
}

/// The local address in WSARecvMsg's control data: IP_PKTINFO or IPV6_PKTINFO.
pub(super) fn local_address(control: &[u8]) -> Option<IpAddr> {
    let header = std::mem::size_of::<CMSGHDR>();
    let mut offset = 0;
    while offset + header <= control.len() {
        // SAFETY: the header lies within `control`, and an unaligned read needs no alignment.
        let message = unsafe {
            control
                .as_ptr()
                .add(offset)
                .cast::<CMSGHDR>()
                .read_unaligned()
        };
        if message.cmsg_len < header || offset + message.cmsg_len > control.len() {
            return None;
        }
        let data = &control[offset + header..offset + message.cmsg_len];
        if message.cmsg_level == IPPROTO_IP.0
            && message.cmsg_type == IP_PKTINFO
            && data.len() >= std::mem::size_of::<IN_PKTINFO>()
        {
            // SAFETY: `data` holds an IN_PKTINFO (checked above), read unaligned; every bit
            // pattern is a valid address.
            let address = unsafe {
                data.as_ptr()
                    .cast::<IN_PKTINFO>()
                    .read_unaligned()
                    .ipi_addr
                    .S_un
                    .S_addr
            };
            return Some(std::net::Ipv4Addr::from(address.to_ne_bytes()).into());
        }
        if message.cmsg_level == IPPROTO_IPV6.0
            && message.cmsg_type == IPV6_PKTINFO
            && data.len() >= std::mem::size_of::<IN6_PKTINFO>()
        {
            // SAFETY: `data` holds an IN6_PKTINFO (checked above), read unaligned; every bit
            // pattern is a valid address.
            let address = unsafe {
                data.as_ptr()
                    .cast::<IN6_PKTINFO>()
                    .read_unaligned()
                    .ipi6_addr
                    .u
                    .Byte
            };
            return Some(IpAddr::from(address).to_canonical());
        }
        offset += message.cmsg_len.next_multiple_of(8);
    }
    None
}

fn last_error() -> std::io::Error {
    // SAFETY: WSAGetLastError only reads this thread's last Winsock error.
    std::io::Error::from_raw_os_error(unsafe { WSAGetLastError() }.0)
}

/// High-resolution deadline timer also used by the desktop audio threads.
pub struct Timer(HANDLE);
impl Timer {
    pub fn new() -> Result<Self> {
        // SAFETY: Null attributes and name create a new unnamed timer; Timer closes it in Drop.
        unsafe {
            let timer = CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
            .or_else(|_| CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS.0))?;
            Ok(Self(timer))
        }
    }
    pub fn until(&self, deadline: Instant) {
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            let ticks = -(remaining.as_nanos().div_ceil(100).min(i64::MAX as u128) as i64);
            // SAFETY: `self.0` is live for this borrow and `ticks` outlives the call.
            let armed = unsafe { SetWaitableTimer(self.0, &ticks, 0, None, None, false) }.is_ok();
            if armed {
                // SAFETY: `self.0` is live and closed only on Drop.
                let res = unsafe { WaitForSingleObject(self.0, INFINITE) };
                if res != WAIT_OBJECT_0 {
                    std::thread::sleep(remaining);
                    return;
                }
            } else {
                std::thread::sleep(remaining);
                return;
            }
        }
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        // SAFETY: `self.0` is owned by this Timer and closed exactly once here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_address_reads_pktinfo_after_other_control_messages() {
        let mut control = Ancillary::default();
        control.push(IPPROTO_UDP, UDP_SEND_MSG_SIZE, 1200u32);
        control.source([10, 1, 2, 3].into());
        assert_eq!(control.len, 48);
        assert_eq!(
            local_address(&control.bytes[..control.len]),
            Some([10, 1, 2, 3].into())
        );
        let mut control = Ancillary::default();
        let address: IpAddr = "fd7a:115c:a1e0::1".parse().unwrap();
        control.source(address);
        assert_eq!(control.len, 40);
        assert_eq!(local_address(&control.bytes[..control.len]), Some(address));
        // A v4-mapped source is sent, and read back, as IPv4.
        let mut control = Ancillary::default();
        control.source("::ffff:100.64.0.1".parse().unwrap());
        assert_eq!(
            local_address(&control.bytes[..control.len]),
            Some([100, 64, 0, 1].into())
        );
        // Truncated or malformed control data has no address.
        assert_eq!(local_address(&control.bytes[..20]), None);
        assert_eq!(local_address(&[0u8; 32]), None);
    }
}
