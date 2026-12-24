//! The virtual keyboard and mice every stream shares, and the way from session records to them.
use super::{
    Key, Record,
    ei::Ei,
    uinput::{Axis, Description, Device, EV_ABS, EV_KEY, EV_REL, Emit, Report, SYN, available},
    wayland::Virtual,
};
use anyhow::{Context, Result};
use rubylight_linux_desktop::{
    game_mode,
    gamescope::{self, Session},
};
use std::sync::{Arc, Mutex, PoisonError, Weak};

const REL_X: u16 = 0;
const REL_Y: u16 = 1;
const REL_HWHEEL: u16 = 6;
const REL_WHEEL: u16 = 8;
const REL_WHEEL_HI_RES: u16 = 11;
const REL_HWHEEL_HI_RES: u16 = 12;
const BTN_LEFT: u16 = 0x110;
const KEY_LEFTSHIFT: u16 = 42;
const KEY_LEFTCTRL: u16 = 29;

enum Backend {
    Uinput {
        keyboard: Device,
        mouse: Device,
        /// Absolute motion across the whole desktop, a device of its own as in a VM's tablet:
        /// games that read relative motion must not see it.
        tablet: Device,
    },
    Wayland(Virtual),
    Gamescope(Box<Mutex<Ei>>),
}
pub(super) struct Devices {
    backend: Backend,
    /// Scroll not yet a whole notch, vertical and horizontal, for `REL_WHEEL`.
    notches: Mutex<[i32; 2]>,
    /// The first half of a surrogate pair.
    surrogate: Mutex<Option<u16>>,
}
/// Keeps the shared devices plugged.
pub(super) struct Lease(Arc<Devices>);

static DESKTOP: Mutex<Weak<Devices>> = Mutex::new(Weak::new());
static GAME: Mutex<Weak<Devices>> = Mutex::new(Weak::new());

pub(super) fn acquire(game: Option<&Session>) -> Result<Lease> {
    let owner = if game.is_some() { &GAME } else { &DESKTOP };
    let mut slot = owner.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(devices) = slot.upgrade() {
        return Ok(Lease(devices));
    }
    let backend = match game {
        Some(game) => Backend::Gamescope(Box::new(Mutex::new(Ei::connect(game)?))),
        None => desktop_devices()?,
    };
    let devices = Arc::new(Devices::new(backend));
    *slot = Arc::downgrade(&devices);
    Ok(Lease(devices))
}

fn desktop_devices() -> Result<Backend> {
    crate::process::ensure_streaming_session()?;
    anyhow::ensure!(
        !gamescope::reserved(),
        "desktop input is unavailable during a gamescope session"
    );
    if game_mode::active() {
        match Ei::game_mode() {
            Ok(ei) => return Ok(Backend::Gamescope(Box::new(Mutex::new(ei)))),
            Err(error) => tracing::warn!(
                "Gamescope takes no input directly, so the mouse can't jump to a position: {error:#}"
            ),
        }
    }
    match uinput_devices() {
        Ok(backend) => {
            tracing::info!("input goes to uinput devices");
            Ok(backend)
        }
        Err(uinput) => match Virtual::open() {
            Ok(wayland) => {
                tracing::info!(
                    reason = %format!("{uinput:#}"),
                    "input goes to the compositor's virtual devices"
                );
                Ok(Backend::Wayland(wayland))
            }
            Err(wayland) => {
                tracing::debug!(%wayland, "no virtual input through the compositor");
                Err(uinput)
            }
        },
    }
}
fn uinput_devices() -> Result<Backend> {
    let none = &mut std::iter::empty::<u16>();
    let plain = Description {
        name: "",
        id: None,
        phys: None,
        keys: none,
        relative: &[],
        axes: &[],
        properties: &[],
        force_feedback: false,
        leds: &[],
    };
    let keyboard = Device::create(Description {
        name: "Rubylight Keyboard",
        // Every key below the buttons, and the few media keys above them.
        keys: &mut (1u16..=0xf8).chain(0x160..=0x1bd).chain(0x1d0..=0x1df),
        ..plain
    })?;
    let mouse = Device::create(Description {
        name: "Rubylight Mouse",
        id: None,
        phys: None,
        keys: &mut (BTN_LEFT..BTN_LEFT + 8),
        relative: &[
            REL_X,
            REL_Y,
            REL_WHEEL,
            REL_HWHEEL,
            REL_WHEEL_HI_RES,
            REL_HWHEEL_HI_RES,
        ],
        axes: &[],
        properties: &[],
        force_feedback: false,
        leds: &[],
    })?;
    let whole = Axis {
        maximum: 65535,
        ..Default::default()
    };
    let tablet = Device::create(Description {
        name: "Rubylight Absolute Mouse",
        id: None,
        phys: None,
        keys: &mut (BTN_LEFT..BTN_LEFT + 3),
        relative: &[],
        axes: &[(0, whole), (1, whole)],
        properties: &[],
        force_feedback: false,
        leds: &[],
    })?;
    Ok(Backend::Uinput {
        keyboard,
        mouse,
        tablet,
    })
}

/// The evdev key of a key record: a set-1 scan code, extended or not, or a virtual key.
pub(super) fn evdev_key(code: Key, extended: bool) -> Option<u16> {
    match code {
        // Keypad Enter shares its virtual key with Enter.
        Key::Virtual(0x0d) if extended => Some(96),
        Key::Virtual(vk) => crate::keylayout::evdev_of_vk(vk, None),
        Key::Scan(scan) => scan_evdev(scan, extended),
    }
}

/// USB keyboard usage on a Linux evdev keymap. Pause is a key of its
/// own there, separate from the extended Break scan code.
pub(crate) fn hid_evdev(usage: u8) -> Option<u16> {
    if usage == 0x48 {
        return Some(119);
    }
    let (scan, extended) = butterpollo_input_policy::hid_keymap::keyboard_scancode(usage)?;
    scan_evdev(scan, extended)
}

fn scan_evdev(scan: u16, extended: bool) -> Option<u16> {
    if extended {
        return Some(match scan {
            0x1c => 96,
            0x1d => 97,
            0x35 => 98,
            0x37 => 99,
            0x38 => 100,
            0x45 => 69,
            0x46 => 0x19b,
            0x47 => 102,
            0x48 => 103,
            0x49 => 104,
            0x4b => 105,
            0x4d => 106,
            0x4f => 107,
            0x50 => 108,
            0x51 => 109,
            0x52 => 110,
            0x53 => 111,
            0x5b => 125,
            0x5c => 126,
            0x5d => 127,
            0x5e => 116,
            0x5f => 142,
            0x63 => 143,
            0x10 => 165,
            0x19 => 163,
            0x20 => 113,
            0x21 => 140,
            0x22 => 164,
            0x24 => 166,
            0x2e => 114,
            0x30 => 115,
            0x32 => 172,
            0x65 => 217,
            0x66 => 156,
            0x67 => 173,
            0x68 => 128,
            0x69 => 159,
            0x6a => 158,
            0x6b => 157,
            0x6c => 155,
            0x6d => 226,
            _ => return None,
        });
    }
    Some(match scan {
        0x54 => 99,
        1..=0x58 => scan,
        0x64..=0x6e => 183 + scan - 0x64,
        0x76 => 194,
        0x70 => 93,
        0x73 => 89,
        0x79 => 92,
        0x7b => 94,
        0x7d => 124,
        0x7e => 121,
        0xf1 => 123,
        0xf2 => 122,
        _ => return None,
    })
}

/// The US key and shift state that types an ASCII character.
fn ascii_key(c: char) -> Option<(u16, bool)> {
    const ROWS: [(&str, &str, u16); 4] = [
        ("`", "~", 41),
        ("1234567890-=", "!@#$%^&*()_+", 2),
        ("qwertyuiop[]", "QWERTYUIOP{}", 16),
        ("asdfghjkl;'", "ASDFGHJKL:\"", 30),
    ];
    let find = |(plain, shifted, first): (&str, &str, u16)| {
        plain
            .find(c)
            .map(|at| (first + at as u16, false))
            .or_else(|| shifted.find(c).map(|at| (first + at as u16, true)))
    };
    match c {
        '\n' | '\r' => Some((28, false)),
        '\t' => Some((15, false)),
        ' ' => Some((57, false)),
        '\\' => Some((43, false)),
        '|' => Some((43, true)),
        _ => ROWS
            .into_iter()
            .find_map(find)
            .or_else(|| find(("zxcvbnm,./", "ZXCVBNM<>?", 44))),
    }
}

impl Devices {
    fn new(backend: Backend) -> Self {
        Self {
            backend,
            notches: Mutex::default(),
            surrogate: Mutex::default(),
        }
    }

    /// The agent has its own devices. Dropping them releases any unfinished chord or drag
    /// without touching buttons or keys held by a stream.
    pub(super) fn separate_desktop() -> Result<Self> {
        let backend = desktop_devices()?;
        if matches!(backend, Backend::Uinput { .. }) {
            // Give the seat its usual time to discover newly plugged devices before first use.
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        Ok(Self::new(backend))
    }

    fn keys(&self, events: &[(u16, bool)]) -> Result<()> {
        match &self.backend {
            Backend::Uinput { keyboard, .. } => {
                if let &[(code, down)] = events {
                    return keyboard.emit(&[Emit(EV_KEY, code, i32::from(down)), SYN]);
                }
                // A Unicode scalar takes at most 20 transitions. Each key gets a SYN.
                let mut report = [[SYN; 2]; 20];
                for chunk in events.chunks(report.len()) {
                    for (pair, &(code, down)) in report.iter_mut().zip(chunk) {
                        pair[0] = Emit(EV_KEY, code, i32::from(down));
                    }
                    keyboard.emit(report[..chunk.len()].as_flattened())?;
                }
                Ok(())
            }
            Backend::Wayland(wayland) => wayland.keys(events),
            Backend::Gamescope(ei) => ei
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .keys(events),
        }
    }
    /// Types a character: with its US key, or as Ctrl+Shift+U and its number, the way GTK, Qt
    /// with IBus and Chromium take any other one from a keyboard.
    fn type_character(&self, c: char) -> Result<()> {
        let mut events = smallvec::SmallVec::<[(u16, bool); 24]>::new();
        if let Some((key, shift)) = ascii_key(c) {
            if shift {
                events.push((KEY_LEFTSHIFT, true));
            }
            events.extend([(key, true), (key, false)]);
            if shift {
                events.push((KEY_LEFTSHIFT, false));
            }
        } else {
            let held = [KEY_LEFTCTRL, KEY_LEFTSHIFT];
            events.extend(held.map(|key| (key, true)));
            events.extend([(22, true), (22, false)]);
            events.extend(held.map(|key| (key, false)));
            let value = u32::from(c);
            for shift in (0..=value.max(1).ilog2() / 4).rev() {
                let digit = ((value >> (shift * 4)) & 15) as u8;
                let vk = if digit < 10 {
                    b'0' + digit
                } else {
                    b'A' + digit - 10
                };
                let key = u16::from(crate::keylayout::SCANCODES[usize::from(vk)]);
                events.extend([(key, true), (key, false)]);
            }
            events.extend([(57, true), (57, false)]);
        }
        self.keys(&events)
    }
    fn unicode(&self, unit: u16) -> Result<()> {
        let mut surrogate = self
            .surrogate
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if (0xd800..0xdc00).contains(&unit) {
            *surrogate = Some(unit);
            return Ok(());
        }
        let units = [surrogate.take().unwrap_or(unit), unit];
        let units = if units[0] == unit {
            &units[1..]
        } else {
            &units[..]
        };
        for c in char::decode_utf16(units.iter().copied()).flatten() {
            self.type_character(c)?;
        }
        Ok(())
    }
    fn emit(&self, input: Record, out: &mut Report) -> Result<()> {
        match input {
            Record::Key {
                code,
                extended,
                down,
            } => {
                let code =
                    evdev_key(code, extended).context("the client key has no Linux mapping")?;
                self.keys(&[(code, down)])?;
            }
            Record::Unicode { unit, down } => {
                if down {
                    self.unicode(unit)?;
                }
            }
            Record::Absolute { x, y } => {
                debug_assert!(out.is_empty());
                let (x, y) = (x.clamp(0, 65535), y.clamp(0, 65535));
                match &self.backend {
                    Backend::Uinput { tablet, .. } => {
                        tablet.emit(&[Emit(EV_ABS, 0, x), Emit(EV_ABS, 1, y), SYN])?;
                    }
                    Backend::Wayland(wayland) => wayland.absolute(x as u32, y as u32)?,
                    Backend::Gamescope(ei) => ei
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .absolute(x, y)?,
                }
            }
            Record::Relative { x, y } => {
                if x != 0 {
                    out.push(Emit(EV_REL, REL_X, x));
                }
                if y != 0 {
                    out.push(Emit(EV_REL, REL_Y, y));
                }
                out.push(SYN);
            }
            Record::Button { button, down } => {
                // Moonlight sends middle before right. Evdev puts right first.
                let offset = match button {
                    1 => 0,
                    2 => 2,
                    3 => 1,
                    5 => 4,
                    _ => 3,
                };
                out.extend([Emit(EV_KEY, BTN_LEFT + offset, i32::from(down)), SYN]);
            }
            Record::Scroll { amount, horizontal } => {
                let index = usize::from(horizontal);
                let (hi_res, notch) = if horizontal {
                    (REL_HWHEEL_HI_RES, REL_HWHEEL)
                } else {
                    (REL_WHEEL_HI_RES, REL_WHEEL)
                };
                let mut left = self.notches.lock().unwrap_or_else(PoisonError::into_inner);
                left[index] = left[index].saturating_add(amount);
                let whole = left[index] / 120;
                left[index] -= whole * 120;
                out.push(Emit(EV_REL, hi_res, amount));
                if whole != 0 {
                    out.push(Emit(EV_REL, notch, whole));
                }
                out.push(SYN);
            }
        }
        Ok(())
    }
    /// Writes the mouse events collected so far.
    fn flush(&self, out: &mut Report) -> Result<()> {
        if out.is_empty() {
            return Ok(());
        }
        let result = match &self.backend {
            Backend::Uinput { mouse, .. } => mouse.emit(out),
            Backend::Wayland(wayland) => wayland.mouse(out),
            Backend::Gamescope(ei) => ei.lock().unwrap_or_else(PoisonError::into_inner).mouse(out),
        };
        out.clear();
        result
    }
    /// How many of `inputs` went out, in order, and why the next did not.
    pub(super) fn inject(&self, inputs: &[Record]) -> (usize, Result<()>) {
        if crate::process::console_moved_on() {
            return (0, Err(anyhow::anyhow!("the graphical login is inactive")));
        }
        if !matches!(self.backend, Backend::Gamescope(_)) && gamescope::reserved() {
            return (
                0,
                Err(anyhow::anyhow!(
                    "desktop input is unavailable during a gamescope session"
                )),
            );
        }
        let mut mouse = Report::new();
        // Keyboard and tablet writes cannot overtake the buffered mouse. Count a
        // press only once the write that carries it has actually succeeded.
        let mut sent = 0;
        for (index, input) in inputs.iter().enumerate() {
            if matches!(
                input,
                Record::Key { .. } | Record::Unicode { .. } | Record::Absolute { .. }
            ) {
                if let Err(error) = self.flush(&mut mouse) {
                    return (sent, Err(error));
                }
                sent = index;
            }
            if let Err(error) = self.emit(*input, &mut mouse) {
                return (sent, Err(error));
            }
            if mouse.is_empty() {
                sent = index + 1;
            }
        }
        match self.flush(&mut mouse) {
            Ok(()) => (inputs.len(), Ok(())),
            Err(error) => (sent, Err(error)),
        }
    }
}

impl Lease {
    /// Keep a game's handshake moving even before the first key arrives.
    pub(super) fn refresh(&self) -> Result<()> {
        if let Backend::Gamescope(ei) = &self.0.backend {
            ei.lock().unwrap_or_else(PoisonError::into_inner).update()?;
        }
        Ok(())
    }

    /// The route stays fixed for the life of this injector. A disconnected game
    /// must never deliver a key (even its release) to the login desktop.
    pub(super) fn inject(&self, inputs: &[Record]) -> (usize, Result<()>) {
        self.0.inject(inputs)
    }
}

/// Moves the mouse by nothing visible, which counts as activity and lights the displays.
pub(crate) fn nudge() -> Result<()> {
    anyhow::ensure!(
        !gamescope::reserved(),
        "a headless game does not wake the desktop"
    );
    let lease = acquire(None)?;
    let motion = |x| Record::Relative { x, y: 0 };
    // A device plugged just now is opened by the desktop first.
    if available() && Arc::strong_count(&lease.0) == 1 {
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    lease
        .0
        .inject(&[motion(1), motion(-1)])
        .1
        .context("moving the mouse")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_mouse_batch_cannot_claim_a_press_before_a_key() {
        let sink = || Device::test_file(tempfile::tempfile().unwrap());
        let devices = Devices::new(Backend::Uinput {
            keyboard: sink(),
            mouse: Device::test_file(std::fs::File::open("/dev/null").unwrap()),
            tablet: sink(),
        });
        let (sent, result) = devices.inject(&[
            Record::virtual_key(0x41, true),
            Record::Button {
                button: 1,
                down: true,
            },
            Record::Button {
                button: 2,
                down: true,
            },
            Record::virtual_key(0x41, false),
        ]);
        assert_eq!(sent, 1);
        assert!(result.is_err());
    }

    fn scan(code: u16, extended: bool) -> Option<u16> {
        evdev_key(Key::Scan(code), extended)
    }
    #[test]
    fn scan_codes_become_evdev_keys() {
        assert_eq!(hid_evdev(0x04), Some(30));
        assert_eq!(hid_evdev(0x48), Some(119));
        assert_eq!(hid_evdev(0x58), Some(96));
        assert_eq!(hid_evdev(0xe4), Some(97));
        assert_eq!(scan(0x1e, false), Some(30));
        assert_eq!(scan(0x4b, true), Some(105));
        assert_eq!(scan(0x4b, false), Some(75));
        assert_eq!(scan(0x1c, true), Some(96));
        assert_eq!(scan(0x64, false), Some(183));
        assert_eq!(scan(0x76, false), Some(194));
    }
    #[test]
    fn ascii_has_us_keys() {
        assert_eq!(ascii_key('a'), Some((30, false)));
        assert_eq!(ascii_key('A'), Some((30, true)));
        assert_eq!(ascii_key('?'), Some((53, true)));
        assert_eq!(ascii_key('='), Some((13, false)));
        assert_eq!(ascii_key('é'), None);
        for c in ' '..='~' {
            assert!(ascii_key(c).is_some(), "{c:?} has no key");
        }
    }
}
