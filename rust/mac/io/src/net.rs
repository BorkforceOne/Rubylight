//! Darwin interfaces and traffic classes for the shared UDP transport.
mod changes;
mod interfaces;
mod qos;
mod routes;
pub use changes::InterfaceChanges;
pub use interfaces::*;
pub use qos::{QosFlow, warm_up_qos};
pub use routes::default_gateways;
pub use rubylight_transport::*;

/// Grow a shared UDP socket under the sender's resize lock. Darwin refuses
/// requests above its limit outright. Find the largest whole MiB it accepts
/// without ever undoing an earlier sender's reservation.
pub fn grow_send_buffer(
    socket: &socket2::SockRef<'_>,
    current: usize,
    wanted: usize,
) -> std::io::Result<()> {
    const MIB: usize = 1 << 20;
    let mut granted = current / MIB;
    let mut refused = wanted.div_ceil(MIB);
    match socket.set_send_buffer_size(wanted) {
        Err(e) if e.raw_os_error() == Some(libc::ENOBUFS) => {}
        result => return result,
    }
    while refused > granted + 1 {
        let next = granted + (refused - granted) / 2;
        match socket.set_send_buffer_size(next * MIB) {
            Ok(()) => granted = next,
            Err(e) if e.raw_os_error() == Some(libc::ENOBUFS) => refused = next,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr, UdpSocket};
    use std::time::Duration;

    #[test]
    fn discovery_uses_lan_addresses_and_wake_uses_their_adapters() -> anyhow::Result<()> {
        assert_eq!(local_mac(Ipv4Addr::LOCALHOST.into())?, "00:00:00:00:00:00");
        assert_eq!(local_mac(Ipv6Addr::LOCALHOST.into())?, "00:00:00:00:00:00");
        let all = unicast_addresses()?;
        let advertised = advertise_addresses()?;
        let adapters = crate::wake::adapters()?;
        for addr in &advertised {
            assert!(!addr.is_loopback() && !addr.is_unspecified());
            assert!(all.contains(addr));
            assert!(
                adapters.iter().any(|a| a.hardware
                    && a.connected
                    && a.index > 0
                    && a.addresses.contains(addr))
            );
        }
        let gateways = default_gateways()?;
        for lan in lan_interfaces()? {
            assert!(advertised.contains(&lan.address.into()));
            assert!(
                lan.gateways
                    .iter()
                    .all(|ip| gateways.contains(&(*ip).into()))
            );
            let mac = local_mac(lan.address.into())?;
            if mac != "00:00:00:00:00:00" {
                assert!(
                    adapters.iter().any(
                        |a| a.physical() && butterpollo_session::wake::format_mac(a.mac) == mac
                    )
                );
            }
        }
        Ok(())
    }

    #[test]
    fn darwin_buffers_and_truncation_preserve_datagram_boundaries() -> anyhow::Result<()> {
        for addr in ["127.0.0.1:0", "[::1]:0"] {
            let sender = UdpSocket::bind(addr)?;
            let receiver = UdpSocket::bind(addr)?;
            receiver.set_read_timeout(Some(Duration::from_secs(1)))?;
            let size = || socket2::SockRef::from(&sender).send_buffer_size();
            let before = size()?;
            configure_udp(&sender)?;
            assert!(size()? >= before);
            set_dont_fragment(&sender, true)?;
            set_dont_fragment(&sender, false)?;
            let target = receiver.local_addr()?;
            sender.send_to(b"oversize", target)?;
            sender.send_to(b"next", target)?;
            let mut buf = [0; 4];
            assert_eq!(
                receive_datagram(&receiver, &mut buf)
                    .unwrap_err()
                    .raw_os_error(),
                Some(libc::EMSGSIZE)
            );
            let (n, peer) = receive_datagram(&receiver, &mut buf)?;
            assert_eq!(&buf[..n], b"next");
            assert_eq!(peer, sender.local_addr()?);
        }
        Ok(())
    }
}
