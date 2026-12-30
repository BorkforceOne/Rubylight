//! Virtual USB devices on a Mac, through the separately installed app MacUSBIP.
//!
//! macOS has no USB/IP client of its own. MacUSBIP (BSD 2-Clause, Tarek Wasfy) attaches a USB/IP
//! export to a virtual host controller without a kernel extension or a password. Rubylight never
//! ships, downloads or installs it: it looks for the app, checks who signed it, and runs its
//! command line once per device.
//!
//! A device is there exactly as long as its helper process lives. Each helper runs under a small
//! supervisor that ends it when this host's end of a pipe closes, so a host that crashes takes its
//! devices with it. A record per helper lets the next host end one that outlived both.

use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader},
    net::SocketAddr,
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Condvar, Mutex, Once,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

/// The app's bundle identifier, which its signature carries. Read from release 0.1.58 with
/// `codesign -dv`: the author's name is spelled this way in it.
const BUNDLE_ID: &str = "com.tarekwqasfy.usbip";
/// The Developer ID team that signs MacUSBIP's releases.
const TEAM_ID: &str = "9NND3237CS";
const APP: &str = "USBIP Client.app";
const BINARY: &str = "Contents/MacOS/USBIPMac";
/// The helper answers within a quarter of a second; this covers a Mac under load.
const ATTACH_WAIT: Duration = Duration::from_secs(10);
/// How long a helper gets to remove its device before it is killed, which removes it too.
const END_WAIT: Duration = Duration::from_secs(3);
/// How long the export waits to learn which process it expects.
const PEER_WAIT: Duration = Duration::from_secs(2);
const RECORDS: &str = "usb-helpers";

/// Keep ownership of the child until it has exited, even if the host is killed.
/// The owner is the only process signalling the helper, so the PID cannot be
/// recycled between checking it and escalating to SIGKILL.
fn supervise(mut child: Child) -> Result<()> {
    use std::io::Write;
    let mut pipe = libc::pollfd {
        fd: 0,
        events: libc::POLLIN,
        revents: 0,
    };
    let mut output = child.stdout.take().context("missing USB helper output")?;
    let relay = writeln!(std::io::stdout(), "HELPER_PID {}", child.id()).and_then(|_| {
        std::thread::Builder::new()
            .name("usb-output".into())
            .spawn(move || {
                let _ = std::io::copy(&mut output, &mut std::io::stdout());
            })
    });
    if relay.is_ok() {
        loop {
            if child.try_wait()?.is_some() {
                return Ok(());
            }
            // SAFETY: one live pollfd for the host's pipe. EOF is also readable.
            let ready = unsafe { libc::poll(&mut pipe, 1, 100) };
            if ready > 0
                || (ready < 0
                    && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted)
            {
                break;
            }
        }
    }
    Live.signal(child.id() as i32, libc::SIGTERM);
    let deadline = Instant::now() + Duration::from_secs(2);
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            child.wait()?;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    relay?;
    Ok(())
}

/// Hidden supervisor entry point. Resolve and verify the installed app here,
/// immediately before spawning it. The caller cannot select a program to run.
pub fn watch_mac_usb(tcp: u16, busid: &str) -> Result<()> {
    ensure!(tcp != 0 && valid_bus(busid), "invalid USB/IP attachment");
    let path = binary(&AtomicBool::new(false)).context("MacUSBIP signature not accepted")?;
    let mut command = Command::new(&path);
    command
        .args(["--usbip-cli", "attach"])
        .arg(format!("127.0.0.1:{tcp}"))
        .arg(busid);
    supervise(
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?,
    )
}

fn valid_bus(busid: &str) -> bool {
    !busid.is_empty()
        && busid.len() <= 32
        && busid
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
}

/// What this module asks of other processes. Tests answer for them.
pub(super) trait Processes {
    /// When `pid` started, if it runs: a number that tells it from a later process of that id.
    fn started(&self, pid: i32) -> Option<u64>;
    fn path(&self, pid: i32) -> Option<PathBuf>;
    fn signal(&self, pid: i32, signal: i32);
}

struct Live;
impl Processes for Live {
    fn started(&self, pid: i32) -> Option<u64> {
        // SAFETY: an all-zero proc_bsdinfo is valid, and the call writes at most its size.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
        // SAFETY: the buffer is live and `size` bytes long.
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                std::ptr::from_mut(&mut info).cast(),
                size,
            )
        };
        // A zombie has ended and holds no device.
        (got == size && info.pbi_status != libc::SZOMB)
            .then_some(info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
    }
    fn path(&self, pid: i32) -> Option<PathBuf> {
        let mut buffer = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the buffer is live and as long as stated.
        let length =
            unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        (length > 0).then(|| {
            use std::os::unix::ffi::OsStrExt;
            PathBuf::from(std::ffi::OsStr::from_bytes(&buffer[..length as usize]))
        })
    }
    fn signal(&self, pid: i32, signal: i32) {
        // SAFETY: kill takes no pointers.
        unsafe { libc::kill(pid, signal) };
    }
}

/// Whether process `pid` holds the TCP connection from loopback port `local` to port `remote`.
/// Any program on the Mac can reach a loopback port. Only the helper this host started may
/// import its device.
fn owns_connection(pid: i32, local: u16, remote: u16) -> bool {
    // <sys/proc_info.h>: struct socket_fdinfo, read by offset because libc has no binding.
    const PROC_PIDFDSOCKETINFO: i32 = 3;
    const SIZE: usize = 792;
    const KIND: usize = 256;
    const REMOTE_PORT: usize = 264;
    const LOCAL_PORT: usize = 268;
    const SOCKINFO_TCP: i32 = 2;
    let entry = std::mem::size_of::<libc::proc_fdinfo>();
    // SAFETY: a null buffer asks for the size needed.
    let needed =
        unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    if needed <= 0 {
        return false;
    }
    // Room for descriptors opened since.
    let mut descriptors = vec![
        libc::proc_fdinfo {
            proc_fd: 0,
            proc_fdtype: 0
        };
        needed as usize / entry + 16
    ];
    // SAFETY: the buffer is live and as long as stated.
    let filled = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDLISTFDS,
            0,
            descriptors.as_mut_ptr().cast(),
            (descriptors.len() * entry) as i32,
        )
    };
    if filled <= 0 {
        return false;
    }
    descriptors.truncate(filled as usize / entry);
    let word = |info: &[u8; SIZE], at: usize| {
        i32::from_ne_bytes([info[at], info[at + 1], info[at + 2], info[at + 3]])
    };
    // The kernel keeps a port in network order in the low half of an int.
    let port = |info: &[u8; SIZE], at: usize| u16::from_be(word(info, at) as u16);
    descriptors
        .iter()
        .filter(|descriptor| descriptor.proc_fdtype == libc::PROX_FDTYPE_SOCKET as u32)
        .any(|descriptor| {
            let mut info = [0u8; SIZE];
            // SAFETY: the buffer is live and as long as stated.
            let got = unsafe {
                libc::proc_pidfdinfo(
                    pid,
                    descriptor.proc_fd,
                    PROC_PIDFDSOCKETINFO,
                    info.as_mut_ptr().cast(),
                    SIZE as i32,
                )
            };
            got == SIZE as i32
                && word(&info, KIND) == SOCKINFO_TCP
                && port(&info, LOCAL_PORT) == local
                && port(&info, REMOTE_PORT) == remote
        })
}

/// Where the app may be: beside the host, then the user's and the Mac's Applications.
fn candidates(exe: Option<&Path>, home: Option<&Path>) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    if let Some(folder) = exe.and_then(Path::parent) {
        folders.push(folder.to_owned());
        // A host inside an app bundle: the folder that app is in.
        if let Some(beside) = folder
            .ancestors()
            .find(|path| path.extension().is_some_and(|e| e == "app"))
            .and_then(Path::parent)
        {
            folders.push(beside.to_owned());
        }
    }
    if let Some(home) = home {
        folders.push(home.join("Applications"));
    }
    folders.push("/Applications".into());
    folders.into_iter().map(|folder| folder.join(APP)).collect()
}

/// Whether the app at `app` is MacUSBIP as its author signed it: the bundle identifier, the
/// Developer ID team and an intact seal. The host runs a program it did not ship.
fn signed(app: &Path, until: Instant, cancel: &AtomicBool) -> bool {
    let requirement = format!(
        "-R=identifier \"{BUNDLE_ID}\" and anchor apple generic and certificate leaf[subject.OU] = \"{TEAM_ID}\""
    );
    let mut command = Command::new("/usr/bin/codesign");
    command
        .args(["--verify", "--strict", "--all-architectures"])
        .arg(requirement)
        .arg(app)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    verified(&mut command, until, cancel)
}

fn verified(command: &mut Command, until: Instant, cancel: &AtomicBool) -> bool {
    let expired = || cancel.load(Ordering::Acquire) || Instant::now() >= until;
    if expired() {
        return false;
    }
    let Ok(mut child) = command.spawn() else {
        return false;
    };
    while !expired() {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

/// Whether only this user and the Mac's administrators can change `file`, going by the owner and
/// mode of it and every folder above: another user could swap the app between check and start.
fn protected(file: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    const ADMINS: [u32; 2] = [0, 80];
    // SAFETY: geteuid has no preconditions.
    let own = unsafe { libc::geteuid() };
    let Ok(real) = file.canonicalize() else {
        return false;
    };
    real.ancestors().all(|path| {
        path.metadata().is_ok_and(|meta| {
            let (mode, sticky) = (meta.mode(), meta.is_dir() && meta.mode() & 0o1000 != 0);
            (meta.uid() == 0 || meta.uid() == own)
                && (sticky
                    || mode & 0o002 == 0 && (mode & 0o020 == 0 || ADMINS.contains(&meta.gid())))
        })
    })
}

/// The app whose program is at `binary`, None when that is no `BINARY` of one.
fn bundle(binary: &Path) -> Option<&Path> {
    binary.ends_with(BINARY).then(|| {
        binary
            .ancestors()
            .nth(Path::new(BINARY).components().count())
    })?
}

/// What a file is now, to notice a replaced app.
fn stamp(path: &Path) -> Option<(u64, std::time::SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}

type Checked = (PathBuf, (u64, std::time::SystemTime), bool);
static CHECKED: Mutex<Vec<Checked>> = Mutex::new(Vec::new());

/// The helper's program, when the app is installed and its signature holds. The signature is
/// checked once for each app as it is on disk (50 ms), and again before the app runs.
fn binary(cancel: &AtomicBool) -> Option<PathBuf> {
    let until = Instant::now() + Duration::from_secs(2);
    let exe = std::env::current_exe().ok();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    for app in candidates(exe.as_deref(), home.as_deref()) {
        // Checked and started by its real path, so no link can lead elsewhere in between.
        let Ok(binary) = app.join(BINARY).canonicalize() else {
            continue;
        };
        let Some(app) = bundle(&binary) else { continue };
        if !protected(&binary) {
            tracing::warn!(app = %app.display(), "other users of this Mac can change this app; controllers do not use it");
            continue;
        }
        let Some(now) = stamp(&binary) else { continue };
        let known = CHECKED
            .lock()
            .unwrap()
            .iter()
            .find(|(path, was, _)| *path == binary && *was == now)
            .map(|(.., good)| *good);
        let good = if let Some(good) = known {
            good
        } else {
            // Verification may run for seconds. Do not block unrelated cache lookups or
            // turn an interrupted verification into a permanent negative cache entry.
            let good = signed(app, until, cancel);
            if cancel.load(Ordering::Acquire) || Instant::now() >= until {
                return None;
            }
            if !good {
                tracing::warn!("the installed USBIP Client signature was not accepted");
            }
            let mut checked = CHECKED.lock().unwrap();
            checked.retain(|(path, ..)| *path != binary);
            checked.push((binary.clone(), now, good));
            good
        };
        if good {
            return Some(binary);
        }
    }
    None
}

/// One helper process and the device it holds.
struct Running {
    id: u32,
    tcp: u16,
    supervisor: Child,
    /// Closing it ends the helper.
    hold: Option<ChildStdin>,
    helper: Arc<Mutex<Option<i32>>>,
    record: Arc<Mutex<Option<PathBuf>>>,
}

impl Running {
    /// Removes the device: asks the helper to, and kills it when it takes longer than `within`.
    fn end(mut self, within: Duration) {
        drop(self.hold.take());
        let deadline = Instant::now() + within;
        let ended = loop {
            match self.supervisor.try_wait() {
                Ok(Some(_)) | Err(_) => break true,
                Ok(None) if Instant::now() >= deadline => break false,
                Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        if !ended {
            // The supervisor owns this private process group until it is reaped.
            // SAFETY: a live unreaped child leads the group created in start_command.
            unsafe { libc::kill(-(self.supervisor.id() as i32), libc::SIGKILL) };
            let _ = self.supervisor.kill();
            let _ = self.supervisor.wait();
        }
        // Synchronize with registration in the reader, including a late first line.
        *self.helper.lock().unwrap() = Some(-1);
        if let Some(record) = self.record.lock().unwrap().take() {
            let _ = std::fs::remove_file(record);
        }
        let mut peers = PEERS.0.lock().unwrap();
        if peers.get(&self.tcp).is_some_and(|(id, _)| *id == self.id) {
            peers.remove(&self.tcp);
        }
    }
}

type Peers = BTreeMap<u16, (u32, i32)>;
/// The helper expected at each export's port: its attachment and its process.
static PEERS: (Mutex<Peers>, Condvar) = (Mutex::new(BTreeMap::new()), Condvar::new());
static ATTACHED: Mutex<BTreeMap<(u16, String), Running>> = Mutex::new(BTreeMap::new());
static NEXT: AtomicU32 = AtomicU32::new(1);
/// Removals under way, which the host's end waits for.
static ENDING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

/// Counts a removal that runs aside until it is dropped.
pub(super) struct Ending(());
impl Ending {
    pub(super) fn begin() -> Self {
        *ENDING.0.lock().unwrap() += 1;
        Self(())
    }
}
impl Drop for Ending {
    fn drop(&mut self) {
        *ENDING.0.lock().unwrap() -= 1;
        ENDING.1.notify_all();
    }
}

fn records() -> Result<PathBuf> {
    let folder = crate::runtime_dir()?.join(RECORDS);
    std::fs::create_dir_all(&folder)?;
    Ok(folder)
}

/// Notes a helper for the host that starts after a crash: who started it, and which process
/// it is.
fn record(processes: &impl Processes, folder: &Path, helper: i32) -> Option<PathBuf> {
    let host = std::process::id() as i32;
    let line = format!(
        "{host} {} {helper} {}\n",
        processes.started(host)?,
        processes.started(helper)?
    );
    let path = folder.join(format!("{host}-{helper}"));
    std::fs::write(&path, line).ok()?;
    Some(path)
}

/// Ends the helpers of hosts that are gone, and only those: a record names the host that
/// started the helper and the helper, each with its start time, so neither a live host's
/// devices nor a later process with a recycled id is touched. Returns the helpers it ended.
pub(super) fn sweep(processes: &impl Processes, folder: &Path, wait: Duration) -> Vec<i32> {
    let mut ended = Vec::new();
    let Ok(entries) = std::fs::read_dir(folder) else {
        return ended;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let fields: Option<Vec<u64>> = std::fs::read_to_string(&path).ok().and_then(|text| {
            text.split_whitespace()
                .map(|field| field.parse().ok())
                .collect()
        });
        let Some(&[host, host_started, helper, helper_started]) = fields.as_deref() else {
            let _ = std::fs::remove_file(&path);
            continue;
        };
        let (host, helper) = (host as i32, helper as i32);
        if processes.started(host) == Some(host_started) {
            continue;
        }
        let alive = || processes.started(helper) == Some(helper_started);
        if alive()
            && processes
                .path(helper)
                .is_some_and(|path| path.ends_with(BINARY))
        {
            tracing::warn!(
                pid = helper,
                "ending a USB helper an earlier host left behind"
            );
            processes.signal(helper, libc::SIGTERM);
            let deadline = Instant::now() + wait;
            while alive() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(10));
            }
            if alive() {
                processes.signal(helper, libc::SIGKILL);
            }
            ended.push(helper);
        }
        let _ = std::fs::remove_file(&path);
    }
    ended
}

/// Removes what an earlier host of this login left behind. Once in this host's life.
pub fn clean_up_after_earlier_hosts() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if let Ok(folder) = records() {
            sweep(&Live, &folder, END_WAIT);
        }
    });
}

/// MacUSBIP, found and checked. Each one carries its own cancellation, so an attachment that
/// is no longer wanted stops waiting.
pub struct UsbipDriver {
    binary: PathBuf,
    cancel: Arc<AtomicBool>,
}

impl UsbipDriver {
    pub fn find() -> Option<Self> {
        Self::find_until_cancelled(Arc::default())
    }
    pub(super) fn find_until_cancelled(cancel: Arc<AtomicBool>) -> Option<Self> {
        clean_up_after_earlier_hosts();
        Some(Self {
            binary: binary(&cancel)?,
            cancel,
        })
    }

    /// Whether the connection from `peer` to the export at `server` is the helper's that this
    /// host started for that export.
    pub fn connected(peer: SocketAddr, server: SocketAddr) -> Result<bool> {
        if peer.ip() != std::net::Ipv4Addr::LOCALHOST
            || server.ip() != std::net::Ipv4Addr::LOCALHOST
        {
            return Ok(false);
        }
        let deadline = Instant::now() + PEER_WAIT;
        let mut peers = PEERS.0.lock().unwrap();
        let pid = loop {
            if let Some((_, pid)) = peers.get(&server.port()) {
                break *pid;
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(false);
            }
            peers = PEERS.1.wait_timeout(peers, deadline - now).unwrap().0;
        };
        drop(peers);
        Ok(owns_connection(pid, peer.port(), server.port()))
    }

    /// Starts a helper that attaches `busid` from the export on loopback port `tcp_port`, and
    /// returns once macOS has the device. The number names this attachment.
    pub fn attach(&self, tcp_port: u16, busid: &str) -> Result<u32> {
        ensure!(valid_bus(busid), "invalid USB/IP bus id");
        let key = (tcp_port, busid.to_owned());
        ensure!(
            !ATTACHED.lock().unwrap().contains_key(&key),
            "USB/IP connection already attached"
        );
        let deadline = Instant::now() + ATTACH_WAIT;
        // Again right before it runs: the app may have been replaced since it was found.
        let app = bundle(&self.binary).context("no app folder")?;
        ensure!(
            protected(&self.binary) && signed(app, deadline, &self.cancel),
            "MacUSBIP is no longer as its author signed it"
        );
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let mut owner = Command::new(std::env::current_exe()?);
        owner
            .arg("--watch-mac-usb")
            .arg(tcp_port.to_string())
            .arg(busid);
        let (running, ready) = start_command(&mut owner, id, tcp_port)?;
        let outcome = loop {
            match ready.recv_timeout(Duration::from_millis(20)) {
                Ok(outcome) => break outcome,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    break Err("the USB helper ended before it attached the device".into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if self.cancel.load(Ordering::Acquire) {
                break Err("the USB attachment was cancelled".into());
            }
            if Instant::now() >= deadline {
                break Err("the USB helper took too long to attach the device".into());
            }
        };
        match outcome {
            Ok(()) => {
                ATTACHED.lock().unwrap().insert(key, running);
                // Another user was switched to meanwhile, after the controllers were removed.
                if crate::process::console_moved_on() {
                    Self::close_owned(tcp_port, busid, Some(id))?;
                    bail!("another user is using this Mac");
                }
                Ok(id)
            }
            Err(why) => {
                running.end(END_WAIT);
                bail!("{why}")
            }
        }
    }

    pub fn detach(&self, port: u32, tcp_port: u16, busid: &str) -> Result<()> {
        Self::close_owned(tcp_port, busid, Some(port))
    }

    pub fn stop(&self, tcp_port: u16, busid: &str) -> Result<()> {
        Self::close_owned(tcp_port, busid, None)
    }

    /// Removes every device this host attached.
    pub fn revoke() {
        let own = std::mem::take(&mut *ATTACHED.lock().unwrap());
        let workers: Vec<_> = own
            .into_values()
            .map(|running| std::thread::spawn(move || running.end(END_WAIT)))
            .collect();
        for worker in workers {
            let _ = worker.join();
        }
    }

    /// Removes this host's device for that export, and nothing else's.
    pub fn close_owned(tcp_port: u16, busid: &str, expected: Option<u32>) -> Result<()> {
        let key = (tcp_port, busid.to_owned());
        let running = {
            let mut attached = ATTACHED.lock().unwrap();
            if let Some(running) = attached.get(&key) {
                ensure!(
                    expected.is_none_or(|wanted| wanted == running.id),
                    "the USB/IP port changed"
                );
            }
            attached.remove(&key)
        };
        if let Some(running) = running {
            running.end(END_WAIT);
        }
        Ok(())
    }
}

type Ready = mpsc::Receiver<std::result::Result<(), String>>;

/// Starts the watched helper and a thread that reads what it says.
fn start_command(owner: &mut Command, id: u32, tcp: u16) -> Result<(Running, Ready)> {
    let mut supervisor = owner
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // A Ctrl+C in the host's terminal reaches the host alone, which removes the device.
        .process_group(0)
        .spawn()
        .context("starting the USB helper")?;
    let hold = supervisor.stdin.take();
    let output = supervisor
        .stdout
        .take()
        .context("the USB helper has no output")?;
    let helper = Arc::new(Mutex::new(None));
    let record_path = Arc::new(Mutex::new(None));
    let (tell, ready) = mpsc::channel();
    let (found, noted) = (helper.clone(), record_path.clone());
    let reader = std::thread::Builder::new()
        .name("usb-helper".into())
        .spawn(move || {
            for line in BufReader::new(output).lines().map_while(|line| line.ok()) {
                if let Some(pid) = line.strip_prefix("HELPER_PID ") {
                    let Ok(pid) = pid.trim().parse::<i32>() else {
                        continue;
                    };
                    let mut current = found.lock().unwrap();
                    if pid <= 1 || current.is_some() {
                        continue;
                    }
                    *current = Some(pid);
                    *noted.lock().unwrap() = records()
                        .ok()
                        .and_then(|folder| record(&Live, &folder, pid));
                    PEERS.0.lock().unwrap().insert(tcp, (id, pid));
                    PEERS.1.notify_all();
                } else if line.starts_with("ATTACH_READY") {
                    let _ = tell.send(Ok(()));
                } else if let Some(why) = line.strip_prefix("ATTACH_FAILED: ") {
                    let _ = tell.send(Err(format!("the USB helper could not attach: {why}")));
                } else {
                    tracing::debug!(attachment = id, "USB helper: {line}");
                }
            }
        });
    let running = Running {
        id,
        tcp,
        supervisor,
        hold,
        helper,
        record: record_path,
    };
    if let Err(error) = reader {
        running.end(END_WAIT);
        return Err(error).context("starting the USB helper's reader");
    }
    Ok((running, ready))
}

/// At the host's end: removes every device and waits, at most `within`, for removals that
/// run aside.
pub fn remove_all(within: Duration) {
    let deadline = Instant::now() + within;
    UsbipDriver::revoke();
    let mut ending = ENDING.0.lock().unwrap();
    while *ending > 0 {
        let now = Instant::now();
        if now >= deadline {
            tracing::warn!(
                left = *ending,
                "virtual controllers were still leaving at the host's end; they leave with it"
            );
            break;
        }
        ending = ENDING.1.wait_timeout(ending, deadline - now).unwrap().0;
    }
}

pub fn invalidate_usbip_cache() {
    CHECKED.lock().unwrap().clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::RefCell,
        net::{Ipv4Addr, TcpListener, TcpStream},
    };

    #[test]
    fn an_app_other_users_can_change_is_not_used() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("helper");
        std::fs::write(&file, "").unwrap();
        let mode = |path: &Path, mode| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(&file, 0o755);
        assert!(protected(&file));
        let app = Path::new("/A/USBIP Client.app");
        assert_eq!(bundle(&app.join(BINARY)), Some(app));
        assert_eq!(bundle(Path::new("/A/B/C/elsewhere")), None);
        mode(&file, 0o757);
        assert!(!protected(&file));
        mode(&file, 0o755);
        mode(folder.path(), 0o777);
        assert!(!protected(&file));
        assert!(!protected(&folder.path().join("missing")));
    }

    #[test]
    fn looks_beside_the_host_then_in_both_applications_folders() {
        let found = candidates(
            Some(Path::new("/opt/Rubylight.app/Contents/MacOS/rubylight")),
            Some(Path::new("/Users/someone")),
        );
        assert_eq!(
            found,
            [
                "/opt/Rubylight.app/Contents/MacOS/USBIP Client.app",
                "/opt/USBIP Client.app",
                "/Users/someone/Applications/USBIP Client.app",
                "/Applications/USBIP Client.app",
            ]
            .map(PathBuf::from)
        );
        assert_eq!(
            candidates(Some(Path::new("/usr/local/bin/rubylight")), None),
            [
                "/usr/local/bin/USBIP Client.app",
                "/Applications/USBIP Client.app"
            ]
            .map(PathBuf::from)
        );
    }

    #[test]
    fn slow_verification_is_cancelled_or_times_out_and_is_reaped() {
        for cancel_early in [false, true] {
            let cancelled = Arc::new(AtomicBool::new(false));
            let started = Instant::now();
            let timeout = if cancel_early {
                let cancel = cancelled.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(50));
                    cancel.store(true, Ordering::Release);
                });
                Duration::from_secs(5)
            } else {
                Duration::from_millis(50)
            };
            assert!(!verified(
                Command::new("/bin/sleep").arg("4"),
                started + timeout,
                &cancelled
            ));
            assert!(started.elapsed() < Duration::from_secs(2));
        }
    }

    #[test]
    fn an_unsigned_app_of_that_name_is_refused() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let app = folder.path().canonicalize()?.join(APP);
        std::fs::create_dir_all(app.join("Contents/MacOS"))?;
        std::fs::write(app.join(BINARY), "#!/bin/sh\n")?;
        assert!(!signed(
            &app,
            Instant::now() + Duration::from_secs(2),
            &AtomicBool::new(false)
        ));
        Ok(())
    }

    /// The layout of the kernel's socket record is read by offset: this proves it on the
    /// macOS the tests run on.
    #[test]
    fn finds_the_process_that_holds_a_loopback_connection() -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let server = listener.local_addr()?;
        let _client = TcpStream::connect(server)?;
        let (_accepted, peer) = listener.accept()?;
        let own = std::process::id() as i32;
        assert!(owns_connection(own, peer.port(), server.port()));
        assert!(!owns_connection(own, peer.port(), server.port() ^ 1));
        assert!(!owns_connection(own, peer.port() ^ 1, server.port()));
        // Another process does not hold it.
        assert!(!owns_connection(1, peer.port(), server.port()));
        Ok(())
    }

    #[test]
    fn a_connection_is_the_helpers_only_when_its_process_holds_it() -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let server = listener.local_addr()?;
        let _client = TcpStream::connect(server)?;
        let (_accepted, peer) = listener.accept()?;
        // The expected helper is some other process.
        PEERS.0.lock().unwrap().insert(server.port(), (0, 1));
        assert!(!UsbipDriver::connected(peer, server)?);
        PEERS
            .0
            .lock()
            .unwrap()
            .insert(server.port(), (0, std::process::id() as i32));
        assert!(UsbipDriver::connected(peer, server)?);
        assert!(!UsbipDriver::connected(
            (Ipv4Addr::UNSPECIFIED, peer.port()).into(),
            server
        )?);
        PEERS.0.lock().unwrap().remove(&server.port());
        Ok(())
    }

    #[derive(Default)]
    struct Fake {
        /// Process, its start time and its program.
        running: RefCell<Vec<(i32, u64, &'static str)>>,
        signals: RefCell<Vec<(i32, i32)>>,
        /// Whether SIGTERM ends a process.
        obeys: bool,
    }
    impl Processes for Fake {
        fn started(&self, pid: i32) -> Option<u64> {
            let running = self.running.borrow();
            running.iter().find(|p| p.0 == pid).map(|p| p.1)
        }
        fn path(&self, pid: i32) -> Option<PathBuf> {
            let running = self.running.borrow();
            running.iter().find(|p| p.0 == pid).map(|p| p.2.into())
        }
        fn signal(&self, pid: i32, signal: i32) {
            self.signals.borrow_mut().push((pid, signal));
            if self.obeys || signal == libc::SIGKILL {
                self.running.borrow_mut().retain(|p| p.0 != pid);
            }
        }
    }
    const HELPER: &str = "/Applications/USBIP Client.app/Contents/MacOS/USBIPMac";

    #[test]
    fn only_helpers_of_hosts_that_are_gone_are_ended() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let write = |name: &str, line: &str| std::fs::write(folder.path().join(name), line);
        // A live host's helper, a dead host's helper, a recycled helper id, a recycled id that
        // is another program, a helper that is gone, and a damaged record.
        write("100-200", "100 7 200 8\n")?;
        write("101-201", "101 7 201 8\n")?;
        write("102-202", "102 7 202 8\n")?;
        write("103-203", "103 7 203 8\n")?;
        write("104-204", "104 7 204 8\n")?;
        write("bad", "not a record")?;
        let fake = Fake {
            obeys: true,
            ..Default::default()
        };
        *fake.running.borrow_mut() = vec![
            (100, 7, "/usr/local/bin/rubylight"),
            (200, 8, HELPER),
            (201, 8, HELPER),
            (202, 9, HELPER),
            (203, 8, "/bin/cat"),
            // Host 104's id went to a later process.
            (104, 99, "/bin/cat"),
        ];
        assert_eq!(sweep(&fake, folder.path(), Duration::ZERO), [201]);
        assert_eq!(*fake.signals.borrow(), [(201, libc::SIGTERM)]);
        let mut left: Vec<_> = std::fs::read_dir(folder.path())?
            .map(|entry| entry.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["100-200"]);
        Ok(())
    }

    #[test]
    fn a_left_behind_helper_that_ignores_the_request_is_killed() -> Result<()> {
        let folder = tempfile::tempdir()?;
        std::fs::write(folder.path().join("101-201"), "101 7 201 8\n")?;
        let fake = Fake::default();
        *fake.running.borrow_mut() = vec![(201, 8, HELPER)];
        assert_eq!(
            sweep(&fake, folder.path(), Duration::from_millis(30)),
            [201]
        );
        assert_eq!(
            *fake.signals.borrow(),
            [(201, libc::SIGTERM), (201, libc::SIGKILL)]
        );
        Ok(())
    }

    #[test]
    fn a_record_names_this_host_and_the_helper_with_their_start_times() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let host = std::process::id() as i32;
        let fake = Fake::default();
        *fake.running.borrow_mut() = vec![(host, 5, "/host"), (300, 6, HELPER)];
        let path = record(&fake, folder.path(), 300).unwrap();
        assert_eq!(std::fs::read_to_string(&path)?, format!("{host} 5 300 6\n"));
        // This host lives: its helper stays.
        assert!(sweep(&fake, folder.path(), Duration::ZERO).is_empty());
        assert!(path.exists());
        Ok(())
    }

    #[test]
    fn fake_owner() -> Result<()> {
        let Some(script) = std::env::var_os("RUBYLIGHT_TEST_MAC_USB_STANDIN") else {
            return Ok(());
        };
        supervise(
            Command::new(script)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()?,
        )
    }

    /// The watching process with a stand-in for the helper: it must end the stand-in when the
    /// host's pipe closes, as it does when the host is killed.
    #[test]
    fn the_helper_ends_when_the_hosts_pipe_closes() -> Result<()> {
        for ignores_term in [true, false] {
            let folder = tempfile::tempdir()?;
            let script = folder.path().join("helper");
            std::fs::write(
                &script,
                format!(
                    "#!/bin/sh\ntrap '{}' TERM\necho ATTACH_READY\nwhile :; do sleep 0.05; done\n",
                    if ignores_term { "" } else { "exit 0" }
                ),
            )?;
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))?;
            let port = 1;
            let mut owner = Command::new(std::env::current_exe()?);
            owner
                .args([
                    "--exact",
                    "input::usb_helper::tests::fake_owner",
                    "--quiet",
                    "--nocapture",
                ])
                .env("RUBYLIGHT_TEST_MAC_USB_STANDIN", &script);
            let (mut running, ready) = start_command(&mut owner, 77, port)?;
            assert_eq!(ready.recv_timeout(Duration::from_secs(5)), Ok(Ok(())));
            let helper = running.helper.lock().unwrap().unwrap();
            assert!(Live.started(helper).is_some());
            assert_eq!(PEERS.0.lock().unwrap().get(&port), Some(&(77, helper)));
            let began = Instant::now();
            drop(running.hold.take());
            // No help from Running::end, as when the host dies.
            while running.supervisor.try_wait()?.is_none()
                && began.elapsed() < Duration::from_secs(4)
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            let gone = Live.started(helper).is_none();
            running.end(Duration::from_secs(1));
            assert!(gone);
            assert!(began.elapsed() < Duration::from_secs(4));
            assert!(Live.started(helper).is_none());
            assert_eq!(PEERS.0.lock().unwrap().get(&port), None);
        }
        Ok(())
    }
}
