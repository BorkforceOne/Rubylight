//! Read default gateways from Darwin's routing table without a privileged routing socket.
use anyhow::{Result, ensure};
use std::{io, net::IpAddr, ptr};

pub(super) struct Route {
    pub index: u32,
    pub gateway: IpAddr,
    pub scoped: bool,
}

pub fn default_gateways() -> Result<Vec<IpAddr>> {
    let mut addresses: Vec<_> = defaults()?.into_iter().map(|route| route.gateway).collect();
    addresses.sort_unstable();
    addresses.dedup();
    Ok(addresses)
}

pub(super) fn defaults() -> Result<Vec<Route>> {
    let mut mib = [
        libc::CTL_NET,
        libc::PF_ROUTE,
        0,
        libc::AF_UNSPEC,
        libc::NET_RT_DUMP,
        0,
    ];
    let mut bytes = Vec::<u8>::new();
    let mut length = 0;
    // A new route can appear between the size query and the read.
    for _ in 0..4 {
        let out = if bytes.is_empty() {
            ptr::null_mut()
        } else {
            bytes.as_mut_ptr().cast()
        };
        // SAFETY: the MIB is initialized, and out is null for sizing or points
        // to length writable bytes. No new value is supplied.
        if unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as _,
                out,
                &mut length,
                ptr::null_mut(),
                0,
            )
        } != 0
        {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ENOMEM) {
                return Err(error.into());
            }
            bytes.clear();
            continue;
        }
        if !bytes.is_empty() || length == 0 {
            return parse(&bytes[..length]);
        }
        bytes.resize(length, 0);
    }
    Err(io::Error::from_raw_os_error(libc::ENOMEM).into())
}

fn parse(mut bytes: &[u8]) -> Result<Vec<Route>> {
    let mut routes = Vec::new();
    while !bytes.is_empty() {
        let size = size_of::<libc::rt_msghdr>();
        ensure!(bytes.len() >= size, "Truncated routing header");
        // SAFETY: a complete integer-only rt_msghdr is present. Darwin aligns
        // individual messages to four bytes, not necessarily to Rust's alignment.
        let header = unsafe { bytes.as_ptr().cast::<libc::rt_msghdr>().read_unaligned() };
        let length = usize::from(header.rtm_msglen);
        ensure!(
            (size..=bytes.len()).contains(&length),
            "Invalid routing message length"
        );
        let fields = &bytes[size..length];
        bytes = &bytes[length..];
        let required = libc::RTA_DST | libc::RTA_GATEWAY;
        if header.rtm_version != libc::RTM_VERSION as u8
            || header.rtm_flags & (libc::RTF_UP | libc::RTF_GATEWAY | libc::RTF_HOST)
                != libc::RTF_UP | libc::RTF_GATEWAY
            || header.rtm_addrs & required != required
        {
            continue;
        }
        // RTAX_DST and RTAX_GATEWAY are the first two sockaddrs.
        let Some((dst, rest)) = address(fields) else {
            continue;
        };
        let Some((gateway, rest)) = address(rest) else {
            continue;
        };
        if !dst.is_unspecified() || gateway.is_unspecified() || dst.is_ipv4() != gateway.is_ipv4() {
            continue;
        }
        // A split default such as 0.0.0.0/1 is not a default route. BSD
        // compresses trailing zeroes of the mask, including the whole /0.
        if header.rtm_addrs & libc::RTA_NETMASK != 0 {
            let Some(&len) = rest.first() else { continue };
            if len > 2
                && rest
                    .get(2..usize::from(len))
                    .is_none_or(|mask| mask.iter().any(|b| *b != 0))
            {
                continue;
            }
        }
        routes.push(Route {
            index: u32::from(header.rtm_index),
            gateway,
            scoped: header.rtm_flags & libc::RTF_IFSCOPE != 0,
        });
    }
    Ok(routes)
}

fn address(bytes: &[u8]) -> Option<(IpAddr, &[u8])> {
    let len = usize::from(*bytes.first()?);
    let ip = super::interfaces::ip(bytes.get(..len)?)?;
    Some((ip, bytes.get(len.next_multiple_of(4)..)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_default_route_supplies_a_gateway() -> Result<()> {
        let size = size_of::<libc::rt_msghdr>();
        let mut bytes = vec![0; size + 48];
        let len = bytes.len() as u16;
        // Darwin's rt_msghdr prefix followed by DST, GATEWAY and NETMASK.
        bytes[..2].copy_from_slice(&len.to_ne_bytes());
        bytes[2] = libc::RTM_VERSION as u8;
        bytes[4..6].copy_from_slice(&5u16.to_ne_bytes());
        bytes[8..12].copy_from_slice(&(libc::RTF_GATEWAY | libc::RTF_UP).to_ne_bytes());
        bytes[12..16].copy_from_slice(
            &(libc::RTA_DST | libc::RTA_GATEWAY | libc::RTA_NETMASK).to_ne_bytes(),
        );
        for addr in bytes[size..].as_chunks_mut::<16>().0 {
            addr[..2].copy_from_slice(&[16, libc::AF_INET as u8]);
        }
        bytes[size + 20..size + 24].copy_from_slice(&[192, 0, 2, 1]);
        let routes = parse(&bytes)?;
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].index, 5);
        assert_eq!(routes[0].gateway, IpAddr::from([192, 0, 2, 1]));
        bytes[size + 36] = 128;
        assert!(parse(&bytes)?.is_empty());
        assert!(parse(&bytes[..size]).is_err());
        Ok(())
    }
}
