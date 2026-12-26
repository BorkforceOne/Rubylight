//! Snapshot interface addresses and link metadata from getifaddrs.
use super::routes;
use anyhow::Result;
use std::{
    collections::BTreeMap,
    ffi::CStr,
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket},
    os::fd::AsRawFd,
    ptr,
};

pub fn host_name() -> Option<String> {
    let mut name = [0u8; 256];
    // SAFETY: the writable buffer is passed with its exact length.
    if unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len()) } != 0 {
        return None;
    }
    let name = CStr::from_bytes_until_nul(&name).ok()?.to_string_lossy();
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

#[derive(Default)]
pub(crate) struct Interface {
    pub name: String,
    pub index: u32,
    pub mac: Option<[u8; 6]>,
    pub addresses: Vec<(IpAddr, u8)>,
    pub connected: bool,
    pub hardware: bool,
    point_to_point: bool,
    mtu: u32,
    bps: u32,
}

impl Interface {
    fn lan(&self) -> bool {
        self.connected && self.hardware && !self.point_to_point
    }

    pub(crate) fn wireless(&self) -> bool {
        // Darwin net/if.h packs ifmediareq to four bytes. Asking for zero
        // entries returns the current medium without triggering a Wi-Fi scan.
        #[repr(C, packed(4))]
        struct Media {
            name: [u8; libc::IFNAMSIZ],
            current: i32,
            mask: i32,
            status: i32,
            active: i32,
            count: i32,
            list: *mut i32,
        }
        let Ok(socket) = UdpSocket::bind("127.0.0.1:0") else {
            return false;
        };
        let mut request = Media {
            name: [0; libc::IFNAMSIZ],
            current: 0,
            mask: 0,
            status: 0,
            active: 0,
            count: 0,
            list: ptr::null_mut(),
        };
        if self.name.len() >= request.name.len() {
            return false;
        }
        request.name[..self.name.len()].copy_from_slice(self.name.as_bytes());
        // _IOWR('i', 56, struct ifmediareq), IFM_NMASK and IFM_IEEE80211.
        const GET_MEDIA: libc::c_ulong =
            0xc000_6938 | ((size_of::<Media>() as libc::c_ulong) << 16);
        // SAFETY: the initialized request has the Darwin ifmediareq layout and
        // requests no list entries. Its name is NUL terminated.
        unsafe {
            libc::ioctl(socket.as_raw_fd(), GET_MEDIA, &mut request) == 0
                && request.active & 0xe0 == 0x80
        }
    }
}

pub(super) fn ip(bytes: &[u8]) -> Option<IpAddr> {
    match i32::from(*bytes.get(1)?) {
        libc::AF_INET => Some(Ipv4Addr::from(<[u8; 4]>::try_from(bytes.get(4..8)?).ok()?).into()),
        libc::AF_INET6 => {
            let mut octets = <[u8; 16]>::try_from(bytes.get(8..24)?).ok()?;
            // Darwin may embed the interface scope in a link-local address.
            if Ipv6Addr::from(octets).is_unicast_link_local() {
                octets[2..4].fill(0);
            }
            Some(Ipv6Addr::from(octets).into())
        }
        _ => None,
    }
}

// Darwin shortens a mask by dropping trailing zero bytes. For example
// an IPv4 /24 takes seven bytes including the sockaddr header.
fn prefix_len(addr: IpAddr, mask: &[u8]) -> u8 {
    let (start, end) = if addr.is_ipv4() { (4, 8) } else { (8, 24) };
    mask.get(start..end.min(mask.len()))
        .unwrap_or_default()
        .iter()
        .map(|byte| byte.count_ones() as u8)
        .sum()
}

struct Addresses(*mut libc::ifaddrs);
impl Drop for Addresses {
    fn drop(&mut self) {
        // SAFETY: getifaddrs allocated this list and ownership has stayed here.
        unsafe { libc::freeifaddrs(self.0) }
    }
}

pub(crate) fn interfaces() -> Result<Vec<Interface>> {
    let mut head = ptr::null_mut();
    // SAFETY: getifaddrs initializes the list on success.
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    let list = Addresses(head);
    let mut next = list.0;
    let mut found = BTreeMap::<String, Interface>::new();
    while !next.is_null() {
        // SAFETY: all pointers in this entry stay live until the list is dropped.
        let entry = unsafe { &*next };
        next = entry.ifa_next;
        if entry.ifa_addr.is_null() || entry.ifa_flags & libc::IFF_LOOPBACK as u32 != 0 {
            continue;
        }
        // SAFETY: getifaddrs supplies a NUL-terminated interface name.
        let name = unsafe { CStr::from_ptr(entry.ifa_name) }
            .to_string_lossy()
            .into_owned();
        let item = found.entry(name.clone()).or_insert_with(|| Interface {
            name,
            ..Default::default()
        });
        let flags = entry.ifa_flags as i32;
        let active = libc::IFF_UP | libc::IFF_RUNNING;
        item.connected = flags & active == active;
        item.point_to_point = flags & libc::IFF_POINTOPOINT != 0;
        // SAFETY: Darwin sockaddrs start with their byte length. Read only
        // that many bytes, including for short or variable-length AF_LINK data.
        let address = unsafe {
            std::slice::from_raw_parts(
                entry.ifa_addr.cast::<u8>(),
                (*entry.ifa_addr).sa_len as usize,
            )
        };
        if address.get(1) == Some(&(libc::AF_LINK as u8)) && address.len() >= 8 {
            item.index = u16::from_ne_bytes([address[2], address[3]]).into();
            let start = 8 + usize::from(address[5]);
            if address[6] == 6 {
                item.mac = address
                    .get(start..start + 6)
                    .and_then(|bytes| bytes.try_into().ok())
                    .filter(|mac| *mac != [0; 6]);
            }
            // enN names the Ethernet and Wi-Fi interfaces. Exclude awdl,
            // tunnels, VM bridges and local peer interfaces from discovery.
            item.hardware = item
                .name
                .strip_prefix("en")
                .is_some_and(|n| n.parse::<u32>().is_ok());
            if !entry.ifa_data.is_null() {
                // SAFETY: getifaddrs provides if_data for AF_LINK records.
                let data = unsafe { entry.ifa_data.cast::<libc::if_data>().read_unaligned() };
                item.mtu = data.ifi_mtu;
                item.bps = data.ifi_baudrate;
            }
        } else if let Some(addr) = ip(address) {
            let prefix = if entry.ifa_netmask.is_null() {
                0
            } else {
                // SAFETY: the netmask sockaddr is part of the same live list.
                let mask = unsafe {
                    std::slice::from_raw_parts(
                        entry.ifa_netmask.cast::<u8>(),
                        (*entry.ifa_netmask).sa_len as usize,
                    )
                };
                prefix_len(addr, mask)
            };
            item.addresses.push((addr, prefix));
        }
    }
    Ok(found.into_values().collect())
}

fn usable(ip: IpAddr) -> bool {
    !ip.is_unspecified()
        && !ip.is_loopback()
        && !ip.is_multicast()
        && match ip {
            IpAddr::V4(ip) => !ip.is_link_local(),
            IpAddr::V6(ip) => !ip.is_unicast_link_local(),
        }
}
fn addresses(accept: impl Fn(&Interface) -> bool) -> Result<Vec<IpAddr>> {
    Ok(interfaces()?
        .into_iter()
        .filter(|item| item.connected && accept(item))
        .flat_map(|item| item.addresses)
        .map(|(ip, _)| ip)
        .filter(|ip| usable(*ip))
        .collect())
}
pub fn unicast_addresses() -> Result<Vec<IpAddr>> {
    addresses(|_| true)
}
pub fn advertise_addresses() -> Result<Vec<IpAddr>> {
    addresses(Interface::lan)
}
pub fn vpn_addresses() -> Result<Vec<IpAddr>> {
    Ok(
        addresses(|item| item.point_to_point || item.name.starts_with("utun"))?
            .into_iter()
            .filter(IpAddr::is_ipv4)
            .collect(),
    )
}
pub fn local_mac(address: IpAddr) -> Result<String> {
    use butterpollo_session::wake::{format_mac, reported_mac};
    if address.to_canonical().is_loopback() {
        return Ok(format_mac(None));
    }
    Ok(reported_mac(
        &crate::wake::adapters()?,
        address,
        crate::wake::armed,
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanInterface {
    pub address: Ipv4Addr,
    pub hardware: bool,
    pub hyper_v: bool,
    pub metric: u32,
    pub gateways: Vec<Ipv4Addr>,
}
impl LanInterface {
    pub fn uplink(&self) -> bool {
        self.hardware || (self.hyper_v && !self.gateways.is_empty())
    }
}
pub fn lan_interfaces() -> Result<Vec<LanInterface>> {
    let routes = routes::defaults()?;
    let mut found = Vec::new();
    for item in interfaces()?.into_iter().filter(Interface::lan) {
        let mut gateways = Vec::new();
        let mut metric = u32::MAX;
        for route in routes.iter().filter(|route| route.index == item.index) {
            if let IpAddr::V4(ip) = route.gateway {
                gateways.push(ip);
                metric = metric.min(u32::from(route.scoped));
            }
        }
        for (addr, _) in item.addresses {
            if let IpAddr::V4(address) = addr
                && usable(addr)
            {
                found.push(LanInterface {
                    address,
                    hardware: item.hardware,
                    hyper_v: false,
                    metric,
                    gateways: gateways.clone(),
                });
            }
        }
    }
    found.sort_by_key(|item| (!item.address.is_private(), item.metric, item.address));
    Ok(found)
}
pub fn lan_addresses() -> Result<Vec<String>> {
    Ok(lan_interfaces()?
        .into_iter()
        .map(|item| item.address.to_string())
        .collect())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Link {
    pub bps: u64,
    pub wireless: bool,
    pub interface: u64,
}

pub(crate) fn source(peer: SocketAddr) -> Option<IpAddr> {
    let peer = socket2::SockAddr::from(peer);
    let socket = socket2::Socket::new(peer.domain(), socket2::Type::DGRAM, None).ok()?;
    socket.connect(&peer).ok()?;
    Some(socket.local_addr().ok()?.as_socket()?.ip().to_canonical())
}

fn routed(peer: SocketAddr) -> Option<Interface> {
    let target = peer.ip().to_canonical();
    if target.is_loopback() {
        return None;
    }
    let local = source(peer)?;
    let all = interfaces().ok()?;
    let has = |item: &Interface, ip| item.addresses.iter().any(|(addr, _)| *addr == ip);
    if all.iter().any(|item| has(item, target)) {
        return None;
    }
    all.into_iter().find(|item| has(item, local))
}
pub fn routed_link(peer: SocketAddr) -> Link {
    let Some(item) = routed(peer) else {
        return Link::default();
    };
    let wireless = item.hardware && item.wireless();
    let bps = if !wireless && item.hardware && item.bps != u32::MAX {
        item.bps.into()
    } else {
        0
    };
    Link {
        interface: item.index.into(),
        wireless,
        bps,
    }
}
pub fn routed_link_bps(peer: SocketAddr) -> u64 {
    routed_link(peer).bps
}
pub fn routed_mtu(peer: SocketAddr) -> Option<u32> {
    routed(peer)
        .filter(|item| item.lan() && item.mtu > 0)
        .map(|item| item.mtu)
}
pub fn routed_same_link(peer: SocketAddr) -> bool {
    routed(peer).is_some_and(|item| {
        item.lan()
            && item.addresses.iter().any(|&(addr, prefix)| {
                let common = match (addr, peer.ip().to_canonical()) {
                    (IpAddr::V4(a), IpAddr::V4(b)) => (u32::from(a) ^ u32::from(b)).leading_zeros(),
                    (IpAddr::V6(a), IpAddr::V6(b)) => {
                        (u128::from(a) ^ u128::from(b)).leading_zeros()
                    }
                    _ => 0,
                };
                prefix > 0 && common >= u32::from(prefix)
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortened_darwin_masks_keep_their_network_prefix() {
        let v4 = Ipv4Addr::LOCALHOST.into();
        assert_eq!(prefix_len(v4, &[7, 2, 0, 0, 255, 255, 255]), 24);
        assert_eq!(prefix_len(v4, &[6, 2, 0, 0, 255, 240]), 12);
        assert_eq!(prefix_len(v4, &[]), 0);
        let mut v6 = [0; 28];
        v6[8..16].fill(255);
        assert_eq!(prefix_len(Ipv6Addr::LOCALHOST.into(), &v6), 64);
    }
}
