//! Application-owned private networks. The provider has its own identity and UDP socket.
//! Only a paired Internet Play tunnel can enter the host through this socket.

use crate::crypto;
use serde_json::{Value, json};
use std::{
    fs, io,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

mod routing;
mod tailscale;
mod zerotier;
pub use routing::{Destination, is_virtual, provider, route};
pub(crate) use routing::{LOST, RETRY, Receiver, answer, listen, probe, send, watch};

const PORT: u16 = 47998;
const LIMIT: usize = 8;
static REGISTRY: OnceLock<Registry> = OnceLock::new();

pub struct Config {
    pub library: PathBuf,
    pub state: PathBuf,
    pub port: u16,
    pub network: String,
    pub planet: Option<PathBuf>,
    pub accept_routes: bool,
    pub stop: Arc<AtomicBool>,
}

pub enum Status {
    Connecting,
    Login(String),
    Approve(String),
    ApprovalPending,
    Online(SocketAddr),
    Error(&'static str),
}

pub trait PacketSocket: Send + Sync {
    fn local_addr(&self) -> io::Result<SocketAddr>;
    fn send_to(&self, data: &[u8], to: SocketAddr) -> io::Result<usize>;
    fn recv_from(&self, data: &mut [u8]) -> io::Result<(usize, SocketAddr)>;
    /// Runs on a separate worker so the SDK cannot stall media I/O.
    fn healthy(&self) -> bool {
        true
    }
    fn path(&self, _peer: IpAddr) -> &'static str {
        "unknown"
    }
}

struct Registry {
    root: PathBuf,
    host: bool,
    edits: Mutex<()>,
    profiles: Mutex<Vec<Arc<Profile>>>,
}
struct Profile {
    id: String,
    provider: String,
    config: Config,
    status: Mutex<Status>,
    socket: RwLock<Option<Arc<dyn PacketSocket>>>,
    routes: routing::Routes,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
}

fn library(provider: &str) -> Option<PathBuf> {
    let name = match (provider, std::env::consts::OS) {
        ("tailscale", "windows") => "rltsnet.dll",
        ("zerotier", "windows") => "libzt-shared.dll",
        ("tailscale", "macos") => "librltsnet.dylib",
        ("zerotier", "macos") => "libzt.dylib",
        ("tailscale", "linux" | "android") => "librltsnet.so",
        ("zerotier", "linux" | "android") => "libzt.so",
        _ => return None,
    };
    if cfg!(target_os = "android") {
        return Some(name.into());
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    if cfg!(target_os = "macos") && dir.ends_with("Contents/MacOS") {
        return Some(dir.parent()?.join("Frameworks").join(name));
    }
    Some(dir.join(name))
}

/// Libraries come from the program installation, never a profile or the working directory.
pub fn available(provider: &str) -> bool {
    library(provider).is_some_and(|path| {
        #[cfg(target_os = "android")]
        // SAFETY: the Android linker resolves this constant soname in the app namespace.
        return if provider == "tailscale" {
            tailscale::available(&path)
        } else {
            zerotier::available(&path)
        };
        #[cfg(not(target_os = "android"))]
        path.is_file()
    })
}

fn https(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("https://") else {
        return false;
    };
    !value.contains(['@', '\\', '#'])
        && !value.chars().any(|c| c.is_control() || c.is_whitespace())
        && !rest.split(['/', '?']).next().unwrap_or_default().is_empty()
}

fn validate(provider: &str, network: &str) -> Result<String, String> {
    match provider {
        "tailscale"
            if network.is_empty()
                || (network.len() <= 256 && !network.contains('?') && https(network)) =>
        {
            Ok(network.trim_end_matches('/').to_owned())
        }
        "zerotier" if zerotier::network_id(network).is_ok() => Ok(network.to_ascii_lowercase()),
        "zerotier" => Err("Enter a managed 16-digit ZeroTier network ID".into()),
        _ => Err(
            "Choose Tailscale with its default or an HTTPS coordination server, or ZeroTier".into(),
        ),
    }
}

fn selector(provider: &str, network: &str) -> String {
    let digest = crypto::sha256(&[provider.as_bytes(), b"/", network.as_bytes()]);
    digest[..16].iter().map(|b| format!("{b:02x}")).collect()
}

fn private_dir(root: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(root)?;
    if fs::symlink_metadata(root)?.file_type().is_symlink() {
        return Err(io::Error::other("Invalid network directory"));
    }
    Ok(())
}

pub fn init(root: &Path) -> Result<(), String> {
    initialize(root, false)
}
pub fn init_host(root: &Path) -> Result<(), String> {
    initialize(root, true)
}

fn initialize(root: &Path, host: bool) -> Result<(), String> {
    let root = std::path::absolute(root)
        .map_err(|_| "No local settings directory")?
        .join("networks");
    if let Some(reg) = REGISTRY.get() {
        return if reg.root == root && reg.host == host {
            Ok(())
        } else {
            Err("Network profile directory changed".into())
        };
    }
    let reg = Registry {
        root: root.clone(),
        host,
        edits: Mutex::new(()),
        profiles: Mutex::new(Vec::new()),
    };
    if REGISTRY.set(reg).is_err() {
        return initialize(root.parent().unwrap(), host);
    }
    if !root.exists() {
        return Ok(());
    }
    private_dir(&root).map_err(|_| "Cannot read network directory")?;
    for entry in fs::read_dir(&root)
        .map_err(|_| "Cannot read networks")?
        .flatten()
    {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Ok(bytes) = fs::read(entry.path().join("profile.json")) else {
            continue;
        };
        let Ok(data) = serde_json::from_slice::<Value>(&bytes) else {
            continue;
        };
        let (Some(provider), Some(network)) = (data["provider"].as_str(), data["network"].as_str())
        else {
            continue;
        };
        if entry.file_name().to_str() == Some(&selector(provider, network)) {
            let _ = add(provider, network, data["acceptRoutes"] == true, false);
        }
    }
    Ok(())
}

pub fn configure(provider: &str, network: &str, accept_routes: bool) -> Result<(), String> {
    add(provider, network.trim(), accept_routes, true)
}

fn add(provider: &str, network: &str, accept_routes: bool, save: bool) -> Result<(), String> {
    let reg = REGISTRY.get().ok_or("Networks are unavailable")?;
    let network = validate(provider, network)?;
    let id = selector(provider, &network);
    let library = library(provider).ok_or("Unsupported platform")?;
    if save && !available(provider) {
        return Err("Network component is missing".into());
    }
    let _edit = reg.edits.lock().unwrap();
    {
        let list = reg.profiles.lock().unwrap();
        if list.len() >= LIMIT {
            return Err("Remove a network before adding another".into());
        }
        if provider == "zerotier" && list.iter().any(|p| p.provider == "zerotier") {
            return Err("Remove the current ZeroTier network before joining another".into());
        }
        if list.iter().any(|p| p.id == id) {
            return Err("Network already added".into());
        }
    }
    let dir = reg.root.join(&id);
    let state = dir.join("node");
    for d in [&reg.root, &dir, &state] {
        private_dir(d).map_err(|_| "Cannot create network directory")?;
    }
    if save {
        let data = json!({"provider":provider,"network":network,"acceptRoutes":accept_routes});
        let file = dir.join("profile.json");
        fs::write(&file, data.to_string()).map_err(|_| "Cannot save network")?;
    }
    let planet = dir.join("planet");
    let planet = (provider == "zerotier" && planet.is_file()).then_some(planet);
    let config = Config {
        library,
        state,
        port: if reg.host { PORT } else { 0 },
        network,
        planet,
        accept_routes,
        stop: Arc::new(AtomicBool::new(false)),
    };
    let profile = Arc::new(Profile {
        id,
        provider: provider.into(),
        config,
        status: Mutex::new(Status::Connecting),
        socket: RwLock::new(None),
        routes: routing::Routes::new(),
        worker: Mutex::new(None),
    });
    reg.profiles.lock().unwrap().push(profile.clone());
    let worker = profile.clone();
    match thread::Builder::new()
        .name(format!("{provider} membership"))
        .spawn(move || worker.run())
    {
        Ok(handle) => *profile.worker.lock().unwrap() = Some(handle),
        Err(_) => *profile.status.lock().unwrap() = Status::Error("Could not start network"),
    }
    Ok(())
}

impl Profile {
    fn run(&self) {
        let report = |s| *self.status.lock().unwrap() = s;
        let mut backoff = Duration::from_secs(1);
        while !self.config.stop.load(Ordering::Acquire) {
            report(Status::Connecting);
            let result = if self.provider == "tailscale" {
                tailscale::open(&self.config, &report)
            } else {
                zerotier::open(&self.config, &report)
            };
            match result {
                Ok(socket) => {
                    backoff = Duration::from_secs(1);
                    self.serve(socket, Duration::from_secs(3));
                    report(Status::Connecting);
                }
                Err(_) => {
                    report(Status::Error(
                        "Network unavailable. Check authorization and the installed component.",
                    ));
                }
            }
            // Also covers provider restarts and accounts awaiting renewed approval.
            let retry = Instant::now() + backoff;
            while Instant::now() < retry && !self.config.stop.load(Ordering::Acquire) {
                thread::sleep(Duration::from_millis(100));
            }
            backoff = (backoff * 2).min(Duration::from_secs(60));
        }
    }

    fn serve(&self, socket: Arc<dyn PacketSocket>, interval: Duration) {
        let Ok(addr) = socket.local_addr() else {
            return;
        };
        *self.socket.write().unwrap() = Some(socket.clone());
        *self.status.lock().unwrap() = Status::Online(addr);
        let healthy = AtomicBool::new(true);
        thread::scope(|scope| {
            let (done, wait) = std::sync::mpsc::channel::<()>();
            let monitor = thread::Builder::new()
                .name("network status".into())
                .spawn_scoped(scope, {
                    let socket = &socket;
                    let healthy = &healthy;
                    move || {
                        while matches!(
                            wait.recv_timeout(interval),
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                        ) {
                            if !socket.healthy() {
                                healthy.store(false, Ordering::Release);
                                break;
                            }
                        }
                    }
                });
            if monitor.is_err() {
                return;
            }
            let mut data = [0; 65536];
            while !self.config.stop.load(Ordering::Acquire) && healthy.load(Ordering::Acquire) {
                match socket.recv_from(&mut data) {
                    Ok((n, peer))
                        if n <= data.len()
                            && !self.config.stop.load(Ordering::Acquire)
                            && healthy.load(Ordering::Acquire) =>
                    {
                        self.routes.dispatch(peer, &mut data[..n])
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock
                                | io::ErrorKind::TimedOut
                                | io::ErrorKind::Interrupted
                        ) =>
                    {
                        continue;
                    }
                    _ => break,
                }
            }
            drop(done);
        });
        *self.status.lock().unwrap() = Status::Connecting;
        // Send the authenticated close while the old socket can still reach the peer.
        self.routes.retire();
        self.socket.write().unwrap().take();
    }
}

pub fn remove(id: &str) -> Result<(), String> {
    let reg = REGISTRY.get().ok_or("Networks are unavailable")?;
    let _edit = reg.edits.lock().unwrap();
    let profile = reg
        .profiles
        .lock()
        .unwrap()
        .iter()
        .find(|p| p.id == id)
        .cloned()
        .ok_or("Unknown network")?;
    let dir = reg.root.join(&profile.id);
    fs::remove_file(dir.join("profile.json")).map_err(|_| "Cannot remove saved network")?;
    profile.config.stop.store(true, Ordering::Release);
    // Do not reopen an identity while an SDK is still flushing its state.
    if let Some(worker) = profile.worker.lock().unwrap().take() {
        let _ = worker.join();
    }
    reg.profiles.lock().unwrap().retain(|p| p.id != id);
    fs::remove_dir_all(dir)
        .map_err(|_| "Network disconnected but its local identity could not be removed")?;
    Ok(())
}

fn profiles() -> Vec<Arc<Profile>> {
    REGISTRY
        .get()
        .map(|reg| reg.profiles.lock().unwrap().clone())
        .unwrap_or_default()
}

/// Only show these fields to the local user. A pending sign-in link may authorize this device.
pub fn status() -> String {
    let list = profiles()
        .iter()
        .map(|p| {
            let (state, detail) = match &*p.status.lock().unwrap() {
                Status::Connecting => ("connecting", String::new()),
                Status::Login(url) if https(url) => ("login", url.clone()),
                Status::Login(_) => ("error", "Invalid sign-in address".into()),
                Status::ApprovalPending => ("approve", String::new()),
                Status::Approve(id) => ("approve", id.clone()),
                Status::Online(addr) => ("online", addr.ip().to_string()),
                Status::Error(msg) => ("error", msg.to_string()),
            };
            json!({
                "id": p.id,
                "provider": p.provider,
                "network": p.config.network,
                "acceptRoutes": p.config.accept_routes,
                "state": state,
                "detail": detail,
            })
        })
        .collect();
    Value::Array(list).to_string()
}

/// Only profile selectors and private endpoints are shared over paired HTTPS.
pub fn destinations() -> Value {
    Value::Array(
        profiles()
            .iter()
            .filter_map(|p| match *p.status.lock().unwrap() {
                Status::Online(address) => Some(json!({"id":p.id,"address":address})),
                _ => None,
            })
            .collect(),
    )
}
