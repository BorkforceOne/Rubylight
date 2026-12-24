//! The PC's own mouse and keyboards, read from evdev: a monitor for takeover and idle detection
//! and for global hotkeys. It reads `/dev/input` and needs the udev access tag or the `input`
//! group; the devices Rubylight itself injects are left out.
use crate::process::Event;
use anyhow::{Result, bail};
use std::{
    collections::{BTreeMap, HashMap},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::fs::OpenOptionsExt,
    },
    path::PathBuf,
    sync::{
        Arc, Mutex, PoisonError, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// One packet, in the terms of Windows Raw Input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawInputPacket {
    Digitizer {
        is_local_device: bool,
    },
    Mouse {
        has_device: bool,
        is_local_device: bool,
        button_flags: u16,
        last_x: i32,
        last_y: i32,
        extra_info: u32,
    },
    Keyboard {
        has_device: bool,
        is_local_device: bool,
        vkey: u16,
        flags: u16,
        extra_info: u32,
    },
}

type Callback = Arc<dyn Fn(RawInputPacket) + Send + Sync>;
type Unhealthy = Arc<dyn Fn() + Send + Sync>;
struct Subscriber {
    packet: Callback,
    unhealthy: Unhealthy,
}
struct Hub {
    // One stable snapshot per read, even when a callback drops a subscription.
    subscribers: Mutex<Arc<HashMap<u64, Arc<Subscriber>>>>,
    healthy: Arc<AtomicBool>,
    f8: AtomicBool,
    alive: Arc<AtomicBool>,
    stop: Event,
}
impl Hub {
    fn subscribers(&self) -> Arc<HashMap<u64, Arc<Subscriber>>> {
        self.subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_healthy(&self, healthy: bool) {
        if self.healthy.swap(healthy, Ordering::AcqRel) && !healthy {
            for subscriber in self.subscribers().values() {
                (subscriber.unhealthy)();
            }
        }
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.stop.set();
    }
}
static HUB: Mutex<Weak<Hub>> = Mutex::new(Weak::new());
static NEXT: AtomicU64 = AtomicU64::new(1);
static LAST_INPUT: Mutex<Option<Instant>> = Mutex::new(None);

/// When the PC's own mouse or keyboard was last used, while the monitor runs.
pub(crate) fn last_input() -> Option<Instant> {
    let hub = HUB
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .upgrade()?;
    if !hub.healthy.load(Ordering::Acquire) {
        return None;
    }
    *LAST_INPUT.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct RawInputSubscription {
    hub: Arc<Hub>,
    id: u64,
}
impl RawInputSubscription {
    pub fn is_healthy(&self) -> bool {
        self.is_alive() && self.hub.healthy.load(Ordering::Acquire)
    }
    /// The ordinary device scan already reads the key capabilities.
    /// A mouse alone is sufficient for takeover, but cannot confirm Work.
    pub(crate) fn has_f8(&self) -> bool {
        self.is_healthy() && self.hub.f8.load(Ordering::Acquire)
    }
    pub fn is_alive(&self) -> bool {
        self.hub.alive.load(Ordering::Acquire)
    }
    pub fn health_flag(&self) -> Arc<AtomicBool> {
        self.hub.healthy.clone()
    }
    pub fn alive_flag(&self) -> Arc<AtomicBool> {
        self.hub.alive.clone()
    }
}
impl Drop for RawInputSubscription {
    fn drop(&mut self) {
        let mut table = self
            .hub
            .subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Arc::make_mut(&mut table).remove(&self.id);
    }
}

const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const EV_ABS: u16 = 3;
const EV_SYN: u16 = 0;
const BTN_LEFT: u16 = 0x110;
const KEY_A: u16 = 30;
const KEY_F8: u16 = 66;
const BTN_TOUCH: u16 = 0x14a;
// Include devices without a letter row, such as a USB numeric keypad or a drawing tablet.
const TAKEOVER_KEYS: [u16; 7] = [KEY_A, 2, 28, 96, BTN_LEFT, 0x140, BTN_TOUCH];

struct Device {
    fd: OwnedFd,
    f8: bool,
    mouse: (i32, i32, u16),
    digitizer: bool,
}

fn bits(fd: &OwnedFd, kind: u16, out: &mut [u8]) -> bool {
    // EVIOCGBIT(kind, len)
    let request = 0x8000_4520u64 | u64::from(kind) | ((out.len() as u64) << 16);
    // SAFETY: the kernel writes at most the length encoded in the request.
    unsafe { libc::ioctl(fd.as_raw_fd(), request as _, out.as_mut_ptr()) >= 0 }
}
fn has(bits: &[u8], bit: u16) -> bool {
    bits.get(usize::from(bit / 8))
        .is_some_and(|b| b & (1 << (bit % 8)) != 0)
}
/// Opens a device that is a real mouse or keyboard; `Ok(None)` for anything else.
fn open(name: &str) -> std::io::Result<Option<Device>> {
    let system = PathBuf::from("/sys/class/input").join(name).join("device");
    let real = std::fs::canonicalize(&system)?;
    // BlueZ also uses UHID for physical Bluetooth keyboards and mice. Only exclude
    // controllers that carry our own UHID_CREATE2 physical path.
    if real.starts_with("/sys/devices/virtual/input")
        || real.starts_with("/sys/devices/platform/vhci_hcd.0")
        || (real.starts_with("/sys/devices/virtual/misc/uhid")
            && std::fs::read_to_string(real.join("phys"))
                .is_ok_and(|s| s.starts_with("rubylight/input")))
    {
        return Ok(None);
    }
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(PathBuf::from("/dev/input").join(name));
    // Access to unrelated devices (power buttons, accelerometers) is not required.
    if file.is_err()
        && let Ok(keys) = std::fs::read_to_string(real.join("capabilities/key"))
        && !TAKEOVER_KEYS.into_iter().any(|key| {
            let bit = u32::from(key);
            keys.split_whitespace()
                .rev()
                .nth((bit / usize::BITS) as usize)
                .and_then(|part| usize::from_str_radix(part, 16).ok())
                .is_some_and(|word| word & (1 << (bit % usize::BITS)) != 0)
        })
    {
        return Ok(None);
    }
    let file = file?;
    let fd = OwnedFd::from(file);
    let mut keys = [0u8; 96];
    if !bits(&fd, EV_KEY, &mut keys) {
        return Err(std::io::Error::last_os_error());
    }
    if !TAKEOVER_KEYS.into_iter().any(|key| has(&keys, key)) {
        return Ok(None);
    }
    Ok(Some(Device {
        fd,
        f8: has(&keys, KEY_F8),
        mouse: (0, 0, 0),
        digitizer: false,
    }))
}

fn scan(devices: &mut BTreeMap<String, Device>) -> (usize, usize) {
    let (mut events, mut refused) = (0, 0);
    let mut present = std::collections::HashSet::new();
    let Ok(entries) = std::fs::read_dir("/dev/input") else {
        devices.clear();
        return (0, 1);
    };
    for entry in entries {
        let Ok(entry) = entry else {
            refused += 1;
            continue;
        };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !name.starts_with("event") {
            continue;
        }
        events += 1;
        present.insert(name.clone());
        if devices.contains_key(&name) {
            continue;
        }
        match open(&name) {
            Ok(Some(device)) => {
                devices.insert(name, device);
            }
            Ok(None) => {}
            Err(_) => refused += 1,
        }
    }
    devices.retain(|name, _| present.contains(name));
    (events, refused)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct InputEvent {
    time: libc::timeval,
    kind: u16,
    code: u16,
    value: i32,
}

/// The mouse's events until one frame ends, or each key at once.
fn packet(device: &mut Device, event: InputEvent) -> Option<RawInputPacket> {
    match (event.kind, event.code) {
        (EV_REL, 0) => device.mouse.0 = device.mouse.0.saturating_add(event.value),
        (EV_REL, 1) => device.mouse.1 = device.mouse.1.saturating_add(event.value),
        // RI_MOUSE_WHEEL and RI_MOUSE_HWHEEL, including high-resolution movement.
        (EV_REL, 8 | 11) => device.mouse.2 |= 0x400,
        (EV_REL, 6 | 12) => device.mouse.2 |= 0x800,
        (EV_KEY, code @ 0x110..=0x114) => {
            let bit = (code - BTN_LEFT) * 2 + u16::from(event.value == 0);
            device.mouse.2 |= 1 << bit;
        }
        // Continued finger or stylus motion matters even without a new contact.
        // Fold X, Y and multi-touch position changes into one packet per frame.
        (EV_ABS, 0 | 1 | 0x35 | 0x36) | (EV_KEY, 0x140..=0x14f) => device.digitizer = true,
        (EV_KEY, code) if event.value != 2 => {
            // VK_NONAME: macro keys and extra buttons still interrupt remote control
            // even when there is no matching Windows shortcut.
            let vkey = crate::keylayout::vk_of_evdev(code).unwrap_or(0xfc);
            return Some(RawInputPacket::Keyboard {
                has_device: true,
                is_local_device: true,
                vkey,
                flags: u16::from(event.value == 0),
                extra_info: 0,
            });
        }
        (EV_SYN, 0) if device.digitizer => {
            device.digitizer = false;
            device.mouse = (0, 0, 0);
            return Some(RawInputPacket::Digitizer {
                is_local_device: true,
            });
        }
        (EV_SYN, 0) if device.mouse != (0, 0, 0) => {
            let (last_x, last_y, button_flags) = std::mem::take(&mut device.mouse);
            return Some(RawInputPacket::Mouse {
                has_device: true,
                is_local_device: true,
                button_flags,
                last_x,
                last_y,
                extra_info: 0,
            });
        }
        _ => {}
    }
    None
}

fn watch_folder() -> Result<OwnedFd> {
    // SAFETY: a new descriptor owned once; the path is a C string.
    unsafe {
        let fd = libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK);
        if fd < 0 {
            bail!("watch /dev/input: {}", std::io::Error::last_os_error());
        }
        let fd = OwnedFd::from_raw_fd(fd);
        // IN_ATTRIB: udev changes the access rights after the node appears.
        if libc::inotify_add_watch(
            fd.as_raw_fd(),
            c"/dev/input".as_ptr(),
            libc::IN_CREATE
                | libc::IN_DELETE
                | libc::IN_ATTRIB
                | libc::IN_MOVED_TO
                | libc::IN_MOVED_FROM
                | libc::IN_DELETE_SELF
                | libc::IN_MOVE_SELF,
        ) < 0
        {
            bail!("watch /dev/input: {}", std::io::Error::last_os_error());
        }
        Ok(fd)
    }
}

/// A lost watch cannot prove that new physical devices will be observed. End the
/// subscription so the watchdog can reopen the directory and rescan from scratch.
fn drain_watch(folder: &OwnedFd) -> bool {
    let mut buffer = [0u8; 4096];
    loop {
        // SAFETY: the live buffer is writable for the supplied length.
        let count =
            unsafe { libc::read(folder.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len()) };
        if count <= 0 {
            return count < 0
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::WouldBlock;
        }
        let mut bytes = &buffer[..count as usize];
        while !bytes.is_empty() {
            if bytes.len() < size_of::<libc::inotify_event>() {
                return false;
            }
            // SAFETY: the header fits but this byte array may be unaligned.
            let event = unsafe {
                bytes
                    .as_ptr()
                    .cast::<libc::inotify_event>()
                    .read_unaligned()
            };
            if event.mask
                & (libc::IN_Q_OVERFLOW
                    | libc::IN_DELETE_SELF
                    | libc::IN_MOVE_SELF
                    | libc::IN_IGNORED
                    | libc::IN_UNMOUNT)
                != 0
            {
                return false;
            }
            let Some(tail) = bytes.get(size_of::<libc::inotify_event>() + event.len as usize..)
            else {
                return false;
            };
            bytes = tail;
        }
    }
}

fn pump(hub: Weak<Hub>, stop: Event, folder: OwnedFd, mut devices: BTreeMap<String, Device>) {
    let mut polls = Vec::<libc::pollfd>::new();
    let mut packets = Vec::with_capacity(32);
    // SAFETY: all-zero evdev records are valid.
    let mut events: [InputEvent; 32] = unsafe { std::mem::zeroed() };
    loop {
        // Device order stays fixed until a rescan. No allocations on normal mouse motion.
        if polls.is_empty() {
            let fds = [stop.fd(), folder.as_raw_fd()]
                .into_iter()
                .chain(devices.values().map(|d| d.fd.as_raw_fd()));
            polls.extend(fds.map(|fd| libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            }));
        }
        // SAFETY: every polled descriptor remains open through this call.
        let ready = unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as _, -1) };
        if ready < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        if polls[0].revents != 0 || polls[1].revents & !libc::POLLIN != 0 {
            return;
        }
        let Some(hub) = hub.upgrade() else { return };
        let rescan = polls[1].revents != 0;
        if rescan && !drain_watch(&folder) {
            return;
        }
        let mut gone = smallvec::SmallVec::<[i32; 2]>::new();
        for (device, poll) in devices.values_mut().zip(&polls[2..]) {
            if poll.revents == 0 {
                continue;
            }
            if poll.revents & !libc::POLLIN != 0 {
                gone.push(poll.fd);
                continue;
            }
            // One batch per ready device keeps a high-rate mouse from starving keys or stop.
            // SAFETY: the live array is writable through the passed length.
            let read =
                unsafe { libc::read(poll.fd, events.as_mut_ptr().cast(), size_of_val(&events)) };
            if read <= 0 {
                if read == 0
                    || !matches!(
                        std::io::Error::last_os_error().kind(),
                        std::io::ErrorKind::Interrupted | std::io::ErrorKind::WouldBlock
                    )
                {
                    gone.push(poll.fd);
                }
                continue;
            }
            for event in &events[..read as usize / size_of::<InputEvent>()] {
                if (event.kind, event.code) == (EV_SYN, 3) {
                    // SYN_DROPPED means that a local input might have gone unnoticed.
                    hub.set_healthy(false);
                    gone.push(poll.fd);
                    break;
                }
                packets.extend(packet(device, *event));
            }
        }
        if !packets.is_empty() {
            *LAST_INPUT.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
            let subscribers = hub.subscribers();
            for packet in packets.drain(..) {
                for subscriber in subscribers.values() {
                    (subscriber.packet)(packet);
                }
            }
        }
        if rescan || !gone.is_empty() {
            devices.retain(|_, device| !gone.contains(&device.fd.as_raw_fd()));
            let (_, refused) = scan(&mut devices);
            hub.f8
                .store(devices.values().any(|d| d.f8), Ordering::Release);
            hub.set_healthy(!devices.is_empty() && refused == 0);
            polls.clear();
        }
    }
}

fn hub() -> Result<Arc<Hub>> {
    let mut slot = HUB.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(hub) = slot.upgrade().filter(|h| h.alive.load(Ordering::Acquire)) {
        return Ok(hub);
    }
    let folder = watch_folder()?;
    let mut devices = BTreeMap::new();
    let (events, refused) = scan(&mut devices);
    if devices.is_empty() && refused > 0 {
        bail!(
            "the PC's own mouse and keyboard cannot be watched: {refused} of {events} input devices refuse this user. Install Rubylight's udev rules, or add the user to the input group"
        );
    }
    let hub = Arc::new(Hub {
        subscribers: Mutex::default(),
        healthy: Arc::new(AtomicBool::new(!devices.is_empty() && refused == 0)),
        f8: AtomicBool::new(devices.values().any(|d| d.f8)),
        alive: Arc::new(AtomicBool::new(true)),
        stop: Event::new()?,
    });
    let (weak, stop, alive) = (Arc::downgrade(&hub), hub.stop.clone(), hub.alive.clone());
    std::thread::Builder::new()
        .name("local-input".into())
        .spawn(move || {
            // A panicking subscriber must not leave the monitor reporting healthy.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                pump(weak.clone(), stop, folder, devices);
            }));
            alive.store(false, Ordering::Release);
            if let Some(hub) = weak.upgrade() {
                hub.set_healthy(false);
            }
            if let Err(payload) = result {
                std::panic::resume_unwind(payload);
            }
        })?;
    *slot = Arc::downgrade(&hub);
    Ok(hub)
}

pub fn subscribe_raw_input(
    on_packet: impl Fn(RawInputPacket) + Send + Sync + 'static,
) -> Result<RawInputSubscription> {
    subscribe_raw_input_monitored(on_packet, || {})
}
pub fn subscribe_raw_input_monitored(
    on_packet: impl Fn(RawInputPacket) + Send + Sync + 'static,
    on_unhealthy: impl Fn() + Send + Sync + 'static,
) -> Result<RawInputSubscription> {
    let hub = hub()?;
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    Arc::make_mut(
        &mut *hub
            .subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    )
    .insert(
        id,
        Arc::new(Subscriber {
            packet: Arc::new(on_packet),
            unhealthy: Arc::new(on_unhealthy),
        }),
    );
    Ok(RawInputSubscription { hub, id })
}

/// Whether someone uses the PC itself: any key, button, wheel, touch or pen stroke at once, a
/// mouse once it really moves. A bump against the desk or a restless sensor is nobody.
#[derive(Default)]
struct Anyone {
    moved: u32,
    since: Option<Instant>,
}

impl Anyone {
    /// Mouse counts within [`Self::WITHIN`] that are a hand on the mouse, under a millimetre.
    const MOVED: u32 = 20;
    const WITHIN: Duration = Duration::from_secs(1);

    fn takes(&mut self, packet: RawInputPacket, now: Instant) -> bool {
        match packet {
            RawInputPacket::Mouse {
                is_local_device: true,
                button_flags,
                last_x,
                last_y,
                ..
            } => {
                if button_flags != 0 {
                    return true;
                }
                if self
                    .since
                    .is_none_or(|since| now.saturating_duration_since(since) > Self::WITHIN)
                {
                    self.since = Some(now);
                    self.moved = 0;
                }
                self.moved = self
                    .moved
                    .saturating_add(last_x.unsigned_abs())
                    .saturating_add(last_y.unsigned_abs());
                self.moved >= Self::MOVED
            }
            RawInputPacket::Keyboard {
                is_local_device, ..
            }
            | RawInputPacket::Digitizer { is_local_device } => is_local_device,
            RawInputPacket::Mouse { .. } => false,
        }
    }
}

/// Calls `on_input` when someone uses the PC's own keyboard, mouse, touch screen or pen. Input a
/// program injects or a stream's device sends never calls it, and it says nothing about the keys.
pub fn watch_anyone(on_input: impl Fn() + Send + Sync + 'static) -> Result<RawInputSubscription> {
    let anyone = Mutex::new(Anyone::default());
    subscribe_raw_input(move |packet| {
        let used = anyone
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .takes(packet, Instant::now());
        if used {
            on_input();
        }
    })
}

/// Watches the PC's own mouse until dropped.
pub struct Watch {
    _subscription: RawInputSubscription,
}
const NOTICE_EVERY: Duration = Duration::from_millis(100);
/// Calls `on_input` when someone uses the PC's own mouse, at most every [`NOTICE_EVERY`].
pub fn watch(on_input: impl Fn() + Send + 'static) -> Result<Watch> {
    let state = Mutex::new((None::<Instant>, on_input));
    Ok(Watch {
        _subscription: subscribe_raw_input(move |packet| {
            if !matches!(packet, RawInputPacket::Mouse { .. }) {
                return;
            }
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            if state.0.is_none_or(|at| at.elapsed() >= NOTICE_EVERY) {
                state.0 = Some(Instant::now());
                (state.1)();
            }
        })?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_of_mouse_events_is_one_packet() {
        let mut device = Device {
            fd: std::fs::File::open("/dev/null").unwrap().into(),
            f8: false,
            mouse: (0, 0, 0),
            digitizer: false,
        };
        let event = |kind, code, value| InputEvent {
            time: libc::timeval {
                tv_sec: 0,
                tv_usec: 0,
            },
            kind,
            code,
            value,
        };
        assert_eq!(packet(&mut device, event(EV_REL, 0, 3)), None);
        assert_eq!(packet(&mut device, event(EV_REL, 1, -2)), None);
        assert_eq!(packet(&mut device, event(EV_KEY, BTN_LEFT, 1)), None);
        assert_eq!(
            packet(&mut device, event(EV_SYN, 0, 0)),
            Some(RawInputPacket::Mouse {
                has_device: true,
                is_local_device: true,
                button_flags: 1,
                last_x: 3,
                last_y: -2,
                extra_info: 0
            })
        );
        assert_eq!(packet(&mut device, event(EV_SYN, 0, 0)), None);
        assert!(matches!(
            packet(&mut device, event(EV_KEY, KEY_A, 1)),
            Some(RawInputPacket::Keyboard {
                vkey: 0x41,
                flags: 0,
                ..
            })
        ));
        assert_eq!(packet(&mut device, event(EV_KEY, KEY_A, 2)), None);
        assert!(matches!(
            packet(&mut device, event(EV_KEY, KEY_F8, 0)),
            Some(RawInputPacket::Keyboard {
                vkey: 0x77,
                flags: 1,
                ..
            })
        ));
        assert_eq!(packet(&mut device, event(EV_ABS, 0x35, 91)), None);
        assert_eq!(packet(&mut device, event(EV_ABS, 0x36, 23)), None);
        assert!(matches!(
            packet(&mut device, event(EV_SYN, 0, 0)),
            Some(RawInputPacket::Digitizer { .. })
        ));
        for (kind, code) in [(EV_KEY, BTN_TOUCH), (EV_KEY, 0x290), (EV_REL, 12)] {
            let input = packet(&mut device, event(kind, code, 1))
                .or_else(|| packet(&mut device, event(EV_SYN, 0, 0)))
                .expect("local touch, macro keys and high-resolution wheels interrupt control");
            assert!(Anyone::default().takes(input, Instant::now()));
        }
    }
}
