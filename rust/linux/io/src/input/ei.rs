//! Send keyboard and pointer reports only to the socket of a private game's gamescope, or of the
//! one that is the whole login in SteamOS' Game Mode.
//! Adapted 2026-12-24 from ouryuk's Rubylight Linux host (#366), GPL-3.0-only.

use super::uinput::{EV_KEY, EV_REL, EV_SYN, Emit};
use anyhow::{Context, Result, ensure};
use rubylight_linux_desktop::{game_mode, gamescope::Session};
use std::{
    ffi::{c_char, c_int, c_void},
    os::{
        fd::{IntoRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    ptr::{null, null_mut},
    time::{Duration, Instant},
};

const DISCONNECT: c_int = 2;
const SEAT_ADDED: c_int = 3;
const DEVICE_ADDED: c_int = 5;
const DEVICE_REMOVED: c_int = 6;
const DEVICE_PAUSED: c_int = 7;
const DEVICE_RESUMED: c_int = 8;
const POINTER: c_int = 1;
const ABSOLUTE: c_int = 2;
const KEYBOARD: c_int = 4;
const SCROLL: c_int = 16;
const BUTTON: c_int = 32;
const CAPABILITIES: [c_int; 5] = [POINTER, ABSOLUTE, KEYBOARD, SCROLL, BUTTON];

type Ptr = *mut c_void;

// libei.h 1.6. Keep desktop streaming independent of the gamescope libraries.
macro_rules! api {
    ($($name:ident: $signature:ty),* $(,)?) => {
        struct Api {
            $($name: $signature,)*
            _library: libloading::Library,
        }
        impl Api {
            fn load() -> Result<Self> {
                // SAFETY: the functions have the declarations below and their library is
                // held for the life of this connection, through the final ei_unref.
                unsafe {
                    let library = libloading::Library::new("libei.so.1")
                        .context("gamescope input needs libei")?;
                    Ok(Self {
                        $($name: *library.get(concat!(stringify!($name), "\0").as_bytes())?,)*
                        _library: library,
                    })
                }
            }
        }
    };
}
api! {
    ei_new_sender: unsafe extern "C" fn(Ptr) -> Ptr,
    ei_configure_name: unsafe extern "C" fn(Ptr, *const c_char),
    ei_setup_backend_fd: unsafe extern "C" fn(Ptr, c_int) -> c_int,
    ei_get_fd: unsafe extern "C" fn(Ptr) -> c_int,
    ei_dispatch: unsafe extern "C" fn(Ptr),
    ei_now: unsafe extern "C" fn(Ptr) -> u64,
    ei_disconnect: unsafe extern "C" fn(Ptr),
    ei_unref: unsafe extern "C" fn(Ptr) -> Ptr,
    ei_get_event: unsafe extern "C" fn(Ptr) -> Ptr,
    ei_event_unref: unsafe extern "C" fn(Ptr) -> Ptr,
    ei_event_get_type: unsafe extern "C" fn(Ptr) -> c_int,
    ei_event_get_seat: unsafe extern "C" fn(Ptr) -> Ptr,
    ei_event_get_device: unsafe extern "C" fn(Ptr) -> Ptr,
    ei_seat_has_capability: unsafe extern "C" fn(Ptr, c_int) -> bool,
    ei_seat_bind_capabilities: unsafe extern "C" fn(Ptr, ...),
    ei_device_ref: unsafe extern "C" fn(Ptr) -> Ptr,
    ei_device_unref: unsafe extern "C" fn(Ptr) -> Ptr,
    ei_device_has_capability: unsafe extern "C" fn(Ptr, c_int) -> bool,
    ei_device_start_emulating: unsafe extern "C" fn(Ptr, u32),
    ei_device_frame: unsafe extern "C" fn(Ptr, u64),
    ei_device_pointer_motion: unsafe extern "C" fn(Ptr, f64, f64),
    ei_device_pointer_motion_absolute: unsafe extern "C" fn(Ptr, f64, f64),
    ei_device_button_button: unsafe extern "C" fn(Ptr, u32, bool),
    ei_device_scroll_discrete: unsafe extern "C" fn(Ptr, i32, i32),
    ei_device_keyboard_key: unsafe extern "C" fn(Ptr, u32, bool),
}

struct Device {
    ptr: Ptr,
    ready: bool,
}

pub(super) struct Ei {
    api: Api,
    context: Ptr,
    devices: Vec<Device>,
    advertised: c_int,
    sequence: u32,
    disconnected: bool,
    /// `None` for the login's own Gamescope.
    game: Option<Session>,
    /// Keys and buttons that are down, by the capability of their device.
    held: Vec<(c_int, u16)>,
}

// SAFETY: the context is not tied to a thread. Its sole owner is behind a mutex.
unsafe impl Send for Ei {}

impl Drop for Ei {
    fn drop(&mut self) {
        // Gamescope lets go of nothing by itself when a connection ends.
        if !self.disconnected {
            for (capability, code) in std::mem::take(&mut self.held) {
                let _ = self.press(capability, code, false);
            }
        }
        // SAFETY: each device is held by one reference, released before its context.
        unsafe {
            for device in &self.devices {
                (self.api.ei_device_unref)(device.ptr);
            }
            (self.api.ei_disconnect)(self.context);
            (self.api.ei_unref)(self.context);
        }
    }
}

impl Ei {
    pub(super) fn connect(game: &Session) -> Result<Self> {
        // A socket name can be taken over while the old compositor still runs. Hand libei
        // the connection we authenticated, without opening the path a second time.
        let fd: OwnedFd = UnixStream::connect(&game.input)
            .context("connecting to the game's input socket")?
            .into();
        let peer = crate::ipc::credentials(&fd)?;
        ensure!(
            u32::try_from(peer.pid).ok() == Some(game.video.pid) && game.alive(),
            "The game's input socket no longer belongs to its compositor"
        );
        Self::open(fd, Some(game.clone()))
    }

    /// Game Mode's own Gamescope. On a real display it ignores the positions of virtual mice.
    pub(super) fn game_mode() -> Result<Self> {
        let socket = game_mode::input_socket().context("Game Mode's Gamescope isn't running")?;
        Self::open(socket.into(), None)
    }

    fn open(fd: OwnedFd, game: Option<Session>) -> Result<Self> {
        let api = Api::load()?;
        // SAFETY: this sender needs no user data.
        let context = unsafe { (api.ei_new_sender)(null_mut()) };
        ensure!(!context.is_null(), "libei failed to open an input context");
        // SAFETY: unique live context. libei takes the socket and closes it on teardown.
        unsafe {
            (api.ei_configure_name)(context, c"Rubylight".as_ptr());
            let status = (api.ei_setup_backend_fd)(context, fd.into_raw_fd());
            if status < 0 {
                (api.ei_unref)(context);
                return Err(std::io::Error::from_raw_os_error(-status))
                    .context("connecting to the game's input socket");
            }
        }
        let mut ei = Self {
            api,
            context,
            devices: Vec::new(),
            advertised: 0,
            sequence: 0,
            disconnected: false,
            game,
            held: Vec::new(),
        };
        ei.wait_for_devices()?;
        Ok(ei)
    }

    /// Binding the seat and resuming its devices takes several round trips. Wait only
    /// on initial connection, so the first control packet cannot race a normal handshake.
    fn wait_for_devices(&mut self) -> Result<()> {
        let deadline = Instant::now() + Duration::from_millis(250);
        let mut poll = libc::pollfd {
            // SAFETY: libei owns this descriptor for the life of the connection.
            fd: unsafe { (self.api.ei_get_fd)(self.context) },
            events: libc::POLLIN,
            revents: 0,
        };
        loop {
            self.update()?;
            if self.advertised != 0
                && CAPABILITIES
                    .into_iter()
                    .all(|cap| self.advertised & cap == 0 || self.device(cap).is_some())
            {
                return Ok(());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                // Seats may advertise optional devices they never supply. Keep the
                // working devices and let update() pick up any late arrivals.
                tracing::warn!("gamescope has not resumed all its input devices");
                return Ok(());
            }
            // SAFETY: one live pollfd. A signal does not reset the deadline.
            if unsafe { libc::poll(&mut poll, 1, left.as_millis().max(1) as i32) } < 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::Interrupted {
                    return Err(error).context("waiting for gamescope input");
                }
            }
        }
    }

    /// A private game must stay bound to the peer authenticated by connect.
    pub(super) fn game_mode_ended(&self) -> bool {
        self.game.is_none() && self.disconnected
    }

    /// After setup, newly available devices never block the input thread.
    pub(super) fn update(&mut self) -> Result<()> {
        ensure!(!self.disconnected, "the game closed its input socket");
        ensure!(
            self.game.as_ref().is_none_or(Session::alive),
            "the game's compositor has stopped"
        );
        let api = &self.api;
        // SAFETY: events belong to this context and are released once. Each device is
        // retained from DEVICE_ADDED through DEVICE_REMOVED or connection teardown.
        unsafe {
            (api.ei_dispatch)(self.context);
            loop {
                let event = (api.ei_get_event)(self.context);
                if event.is_null() {
                    return Ok(());
                }
                let kind = (api.ei_event_get_type)(event);
                match kind {
                    SEAT_ADDED => {
                        let seat = (api.ei_event_get_seat)(event);
                        for cap in CAPABILITIES {
                            if (api.ei_seat_has_capability)(seat, cap) {
                                self.advertised |= cap;
                            }
                        }
                        (api.ei_seat_bind_capabilities)(
                            seat,
                            POINTER,
                            ABSOLUTE,
                            KEYBOARD,
                            SCROLL,
                            BUTTON,
                            null::<c_void>(),
                        );
                    }
                    DEVICE_ADDED => self.devices.push(Device {
                        ptr: (api.ei_device_ref)((api.ei_event_get_device)(event)),
                        ready: false,
                    }),
                    DEVICE_REMOVED | DEVICE_PAUSED | DEVICE_RESUMED => {
                        let ptr = (api.ei_event_get_device)(event);
                        if let Some(i) = self.devices.iter().position(|d| d.ptr == ptr) {
                            if kind == DEVICE_REMOVED {
                                (api.ei_device_unref)(self.devices.swap_remove(i).ptr);
                            } else {
                                self.devices[i].ready = kind == DEVICE_RESUMED;
                                if kind == DEVICE_RESUMED {
                                    self.sequence = self.sequence.wrapping_add(1);
                                    (api.ei_device_start_emulating)(ptr, self.sequence);
                                }
                            }
                        }
                    }
                    _ => {}
                }
                (api.ei_event_unref)(event);
                if kind == DISCONNECT {
                    self.disconnected = true;
                    anyhow::bail!("the game closed its input socket");
                }
            }
        }
    }

    fn device(&self, capability: c_int) -> Option<&Device> {
        self.devices.iter().find(|d| {
            // SAFETY: these are retained device references.
            d.ready && unsafe { (self.api.ei_device_has_capability)(d.ptr, capability) }
        })
    }

    fn send(&self, capability: c_int, emit: impl FnOnce(&Api, Ptr)) -> Result<()> {
        let api = &self.api;
        let device = self
            .device(capability)
            .context("gamescope input device not ready")?;
        emit(api, device.ptr);
        // SAFETY: complete the report on that same live device.
        unsafe { (api.ei_device_frame)(device.ptr, (api.ei_now)(self.context)) };
        Ok(())
    }

    pub(super) fn keys(&mut self, keys: &[(u16, bool)]) -> Result<()> {
        self.update()?;
        for &(code, down) in keys {
            self.press(KEYBOARD, code, down)?;
        }
        Ok(())
    }

    fn press(&mut self, capability: c_int, code: u16, down: bool) -> Result<()> {
        // SAFETY: send supplies a live, resumed device with the capability.
        self.send(capability, |api, device| unsafe {
            if capability == KEYBOARD {
                (api.ei_device_keyboard_key)(device, code.into(), down);
            } else {
                (api.ei_device_button_button)(device, code.into(), down);
            }
        })?;
        self.held.retain(|&held| held != (capability, code));
        if down {
            self.held.push((capability, code));
        }
        Ok(())
    }

    pub(super) fn absolute(&mut self, x: i32, y: i32) -> Result<()> {
        self.update()?;
        let (width, height) = match &self.game {
            Some(game) => (game.width, game.height),
            None => {
                rubylight_linux_desktop::outputs()?
                    .first()
                    .context("Game Mode shows no display")?
                    .mode
            }
        };
        let at = |value, size: u32| f64::from(value) * f64::from(size.saturating_sub(1)) / 65535.;
        let mut at = [at(x, width), at(y, height)];
        if self.game.is_none() {
            at = game_mode::point(at, [width.into(), height.into()]);
        }
        // SAFETY: send supplies a live absolute pointer. Its far edge is exclusive.
        self.send(ABSOLUTE, |api, device| unsafe {
            (api.ei_device_pointer_motion_absolute)(device, at[0].max(0.), at[1].max(0.));
        })
    }

    pub(super) fn mouse(&mut self, events: &[Emit]) -> Result<()> {
        self.update()?;
        let (mut dx, mut dy) = (0, 0);
        for &Emit(kind, code, value) in events {
            // SAFETY: send supplies a live device with the indicated capability for each report.
            unsafe {
                match (kind, code) {
                    (EV_REL, 0) => dx = value,
                    (EV_REL, 1) => dy = value,
                    (EV_SYN, _) if dx != 0 || dy != 0 => {
                        self.send(POINTER, |api, device| {
                            (api.ei_device_pointer_motion)(device, dx.into(), dy.into());
                        })?;
                        (dx, dy) = (0, 0);
                    }
                    (EV_KEY, _) => self.press(BUTTON, code, value != 0)?,
                    // One wheel notch is 120. Gamescope takes down as positive.
                    (EV_REL, 11 | 12) => self.send(SCROLL, |api, device| {
                        let (x, y) = if code == 11 {
                            (0, value.saturating_neg())
                        } else {
                            (value, 0)
                        };
                        (api.ei_device_scroll_discrete)(device, x, y);
                    })?,
                    _ => {}
                }
            }
        }
        Ok(())
    }
}
