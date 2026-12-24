//! Attach a loopback USB/IP import directly to Linux's virtual USB controller.
//! Each attachment keeps its own socket. Closing that connection removes only
//! that device, even if a hub port was reused since a disconnection.
use anyhow::{Context, Result, bail, ensure};
use butterpollo_input_policy::usbip::{BUS_ID, Device, Export};
use rubylight_protocol::usbip as wire;
use socket2::{Domain, Socket, Type};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpStream},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};

const ROOT: &str = "/sys/devices/platform/vhci_hcd.0";
const IMPORT_TIMEOUT: Duration = Duration::from_secs(15);
type AddressPair = (SocketAddr, SocketAddr);
static PENDING: Mutex<BTreeSet<AddressPair>> = Mutex::new(BTreeSet::new());
type Connections = BTreeMap<(u16, String), (u32, TcpStream)>;
static ATTACHED: Mutex<Connections> = Mutex::new(BTreeMap::new());

/// The shared controller code passes the path of the platform's USB/IP interface.
pub(crate) fn usbip_exe() -> Option<PathBuf> {
    UsbipDriver::find().map(|driver| driver.control)
}

/// An attached device; dropping it detaches its own port.
pub(super) struct UsbPad<D: Device> {
    pub(super) export: Option<Export<D>>,
    driver: Option<UsbipDriver>,
    port: u32,
    /// What a test pad does where a real one is detached.
    #[cfg(test)]
    pub(super) on_detach: Option<Box<dyn FnOnce() + Send>>,
}
/// The gamepad thread's priority for a USB/IP server thread, for as long as it runs.
fn input_priority() -> Box<dyn std::any::Any> {
    // Test servers must not raise their priority.
    #[cfg(not(test))]
    let priority: Box<dyn std::any::Any> = Box::new(crate::os_helpers::InputPriority::enter());
    #[cfg(test)]
    let priority: Box<dyn std::any::Any> = Box::new(());
    priority
}
impl<D: Device> UsbPad<D> {
    /// Serves a device on loopback and attaches it.
    pub(super) fn plug(control: &Path, device: D, period: Duration) -> Result<Self> {
        let export = Export::listen_started(device, period, input_priority, |peer, server| {
            UsbipDriver::connected(peer, server).unwrap_or(false)
        })
        .context("starting the USB/IP server")?;
        let driver = UsbipDriver {
            control: control.to_owned(),
        };
        let port = driver.attach(export.port(), BUS_ID)?;
        Ok(Self {
            export: Some(export),
            driver: Some(driver),
            port,
            #[cfg(test)]
            on_detach: None,
        })
    }
    pub(super) fn port(&self) -> u32 {
        self.port
    }
    /// Whether the kernel still has the device.
    pub(super) fn linked(&self) -> bool {
        self.export.as_ref().is_none_or(|export| export.imported())
    }
    #[cfg(test)]
    pub(super) fn stub() -> Self {
        Self {
            export: None,
            driver: None,
            port: 0,
            on_detach: None,
        }
    }
    /// A served device the kernel never attached.
    #[cfg(test)]
    pub(super) fn unlinked(device: D, period: Duration) -> Self {
        Self {
            export: Some(Export::listen(device, period).unwrap()),
            driver: None,
            port: 0,
            on_detach: None,
        }
    }
}
impl<D: Device> Drop for UsbPad<D> {
    fn drop(&mut self) {
        #[cfg(test)]
        if let Some(run) = self.on_detach.take() {
            run();
        }
        if let (Some(driver), Some(export)) = (&self.driver, &self.export)
            && let Err(error) = driver.detach(self.port, export.port(), BUS_ID)
        {
            tracing::warn!(error = format!("{error:#}"), "USB controller detach failed");
        }
    }
}

pub struct UsbipDriver {
    control: PathBuf,
}

/// Reserve the peer address before connecting. The forwarder and the virtual
/// controllers both refuse a different program that reaches the server first.
fn import(server: SocketAddr, busid: &str) -> Result<(TcpStream, wire::Device)> {
    let request = wire::import_request(busid).context("invalid USB/IP bus id")?;
    let socket = Socket::new(Domain::IPV4, Type::STREAM, None)?;
    socket.bind(&SocketAddr::from((Ipv4Addr::LOCALHOST, 0)).into())?;
    let peer = socket
        .local_addr()?
        .as_socket()
        .context("missing USB/IP peer address")?;
    let pair = (peer, server);
    PENDING.lock().unwrap().insert(pair);
    let result = (|| {
        socket.connect_timeout(&server.into(), IMPORT_TIMEOUT)?;
        let mut stream = TcpStream::from(socket);
        stream.set_nodelay(true)?;
        stream.set_write_timeout(Some(IMPORT_TIMEOUT))?;
        stream.set_read_timeout(Some(IMPORT_TIMEOUT))?;
        stream.write_all(&request)?;
        let mut header = [0; wire::OP_HEADER_BYTES];
        stream.read_exact(&mut header)?;
        ensure!(
            header == wire::import_reply(0),
            "the USB/IP import was refused"
        );
        let mut bytes = [0; wire::DEVICE_BYTES];
        stream.read_exact(&mut bytes)?;
        let device = wire::Device::decode(&bytes).context("invalid USB/IP device")?;
        ensure!(
            device.busid == busid && (1..=6).contains(&device.speed),
            "unexpected USB/IP device"
        );
        stream.set_read_timeout(None)?;
        stream.set_write_timeout(None)?;
        Ok((stream, device))
    })();
    PENDING.lock().unwrap().remove(&pair);
    result
}

/// Linux uses separate high-speed and SuperSpeed hubs. VDEV_ST_NULL (4)
/// is the only free state. The kernel resolves races for an empty port.
fn free_ports(status: &str, speed: u32) -> impl Iterator<Item = u32> + '_ {
    let hub = if speed >= 5 { "ss" } else { "hs" };
    status.lines().filter_map(move |line| {
        let mut fields = line.split_whitespace();
        let kind = fields.next()?;
        let port = fields.next()?.parse().ok()?;
        (kind == hub && fields.next()? == "004").then_some(port)
    })
}

impl UsbipDriver {
    pub fn find() -> Option<Self> {
        crate::process::require_kernel_input().ok()?;
        let control = Path::new(ROOT).join("attach");
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .open(&control)
            .ok()?;
        std::fs::File::open(Path::new(ROOT).join("status")).ok()?;
        Some(Self { control })
    }

    pub fn connected(peer: SocketAddr, server: SocketAddr) -> Result<bool> {
        Ok(PENDING.lock().unwrap().remove(&(peer, server)))
    }

    pub fn attach(&self, tcp_port: u16, busid: &str) -> Result<u32> {
        crate::process::require_kernel_input()?;
        let (stream, device) = import(SocketAddr::from((Ipv4Addr::LOCALHOST, tcp_port)), busid)?;
        let mut attached = ATTACHED.lock().unwrap();
        // Serialize the last authorization check with a seat loss revoking
        // already attached devices. Never hold the lock over a network read.
        crate::process::require_kernel_input()?;
        self.attach_imported(&mut attached, stream, device, tcp_port)
    }
    fn attach_imported(
        &self,
        attached: &mut Connections,
        stream: TcpStream,
        device: wire::Device,
        tcp_port: u16,
    ) -> Result<u32> {
        let bus = u16::try_from(device.busnum)?;
        let number = u16::try_from(device.devnum)?;
        let id = (u32::from(bus) << 16) | u32::from(number);
        let fd = stream.as_raw_fd();
        let key = (tcp_port, device.busid);
        ensure!(
            !attached.contains_key(&key),
            "USB/IP connection already attached"
        );
        for index in 0.. {
            let name = if index == 0 {
                "status".to_owned()
            } else {
                format!("status.{index}")
            };
            let status = match std::fs::read_to_string(self.control.with_file_name(name)) {
                Ok(status) => status,
                Err(error) if index > 0 && error.kind() == std::io::ErrorKind::NotFound => break,
                Err(error) => return Err(error.into()),
            };
            for port in free_ports(&status, device.speed) {
                let mut control = std::fs::OpenOptions::new()
                    .write(true)
                    .open(&self.control)?;
                let request = format!("{port} {fd} {id} {}", device.speed);
                match control.write(request.as_bytes()) {
                    Err(error) if error.raw_os_error() == Some(libc::EBUSY) => continue,
                    result => ensure!(result? == request.len(), "short USB attach request"),
                }
                attached.insert(key, (port, stream));
                return Ok(port);
            }
        }
        bail!("no free USB/IP port for this device")
    }

    pub fn detach(&self, port: u32, tcp_port: u16, busid: &str) -> Result<()> {
        Self::close_owned(tcp_port, busid, Some(port))
    }

    pub fn stop(&self, tcp_port: u16, busid: &str) -> Result<()> {
        Self::close_owned(tcp_port, busid, None)
    }

    /// Revoke all of this process's imports when the login loses its seat.
    pub fn revoke() {
        let own = std::mem::take(&mut *ATTACHED.lock().unwrap());
        for (_, stream) in own.into_values() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }

    pub fn close_owned(tcp_port: u16, busid: &str, expected: Option<u32>) -> Result<()> {
        let mut attached = ATTACHED.lock().unwrap();
        let key = (tcp_port, busid.to_owned());
        if let Some((port, stream)) = attached.get(&key) {
            ensure!(
                expected.is_none_or(|wanted| wanted == *port),
                "the USB/IP port changed"
            );
            match stream.shutdown(Shutdown::Both) {
                Err(error) if error.kind() != std::io::ErrorKind::NotConnected => {
                    return Err(error.into());
                }
                _ => {}
            }
            attached.remove(&key);
        }
        Ok(())
    }
}
pub fn invalidate_usbip_cache() {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, net::TcpListener};

    #[test]
    fn only_our_import_can_claim_and_release_its_hub_port() -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        let server = std::thread::spawn(move || -> Result<()> {
            let (mut client, peer) = listener.accept()?;
            client.set_read_timeout(Some(Duration::from_secs(3)))?;
            assert!(UsbipDriver::connected(peer, addr)?);
            assert!(!UsbipDriver::connected(peer, addr)?);
            let mut request = [0; wire::IMPORT_REQUEST_BYTES];
            client.read_exact(&mut request)?;
            assert_eq!(request, wire::import_request("1-2").unwrap());
            let device = wire::Device {
                busid: "1-2".into(),
                busnum: 3,
                devnum: 7,
                speed: 5,
                ..Default::default()
            };
            client.write_all(&wire::import_reply(0))?;
            client.write_all(&device.encode().unwrap())?;
            assert_eq!(client.read(&mut request)?, 0);
            Ok(())
        });
        let (stream, device) = import(addr, "1-2")?;
        let dir = tempfile::tempdir()?;
        let control = dir.path().join("attach");
        fs::write(&control, "")?;
        fs::write(
            dir.path().join("status"),
            "hs 0000 004\nss 0001 006\nss 0009 004\n",
        )?;
        let driver = UsbipDriver { control };
        let request = format!("9 {} 196615 5", stream.as_raw_fd());
        let port =
            driver.attach_imported(&mut ATTACHED.lock().unwrap(), stream, device, addr.port())?;
        assert_eq!(fs::read_to_string(&driver.control)?, request);
        fs::remove_file(&driver.control)?;
        assert!(driver.detach(1, addr.port(), "1-2").is_err());
        driver.detach(port, addr.port(), "1-2")?;
        server.join().unwrap()
    }
}
