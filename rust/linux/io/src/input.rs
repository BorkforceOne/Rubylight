//! Input event dispatch and shared per-session injection state. The event semantics (key
//! ownership between clients, remapping, deferred releases, batching) are the Windows host's own
//! code; what it hands over as `INPUT` records goes to uinput devices, or to a wlroots
//! compositor's virtual devices when uinput is closed to this user.

use anyhow::{Context, Result, bail};
use butterpollo_input_policy::hid_keymap::HidKey;
use butterpollo_input_policy::input::Input as Event;
use butterpollo_input_policy::input_policy::{VHF_AUTO, gamepad_profile};
use rubylight_linux_desktop::{POINT, RECT, gamescope};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    time::{Duration, Instant},
};

pub mod agent;
mod desktop;
mod device;
#[path = "../../../windows/io/src/input/dispatch.rs"]
mod dispatch;
mod display_rect;
#[path = "../../../windows/io/src/input/dualsense_pad.rs"]
mod dualsense_pad;
mod ei;
#[path = "../../../windows/io/src/input/gamepad_backend.rs"]
mod gamepad_backend;
mod gamepad_signal;
#[path = "../../../windows/io/src/input/gamepad_thread.rs"]
mod gamepad_thread;
#[path = "../../../windows/io/src/input/gamepads.rs"]
mod gamepads;
#[path = "../../../windows/io/src/input/keyboard_mouse.rs"]
mod keyboard_mouse;
#[path = "../../../windows/io/src/input/steam_deck_pad.rs"]
mod steam_deck_pad;
#[path = "../../../windows/io/src/input/switch2_pad.rs"]
mod switch2_pad;
#[path = "../../../windows/io/src/input/tap.rs"]
mod tap;
mod touch_pen;
mod uinput;
mod usbip_pad;
mod vgamepad;
mod wayland;
mod win;

pub use desktop::{
    PrivatePads, desktop_refused, ensure_live_dwm, follow_input_desktop, input_desktop_name,
    keep_on_input_desktop, on_input_desktop, raise_sign_in_before_plug, secure_desktop_shown,
};
pub use display_rect::{CursorAt, OsCursorReading, RectHooks, set_cursor_source, set_rect_hooks};
use display_rect::{Lookup, WindowLookup};
pub use gamepad_thread::{GamepadThread, PadReport};
pub use gamepads::Gamepads;
use keyboard_mouse::{
    EXPLICIT_EXTENDED_KEY, is_modifier, keyboard_identity, mapped_keyboard_identity,
};
pub use usbip_pad::{UsbipDriver, invalidate_usbip_cache};
use win::*;

pub(crate) use device::{hid_evdev, nudge};

static HELD: std::sync::Mutex<BTreeMap<(bool, u32), usize>> =
    std::sync::Mutex::new(BTreeMap::new());
/// Which physical keys went out through a virtual keyboard: all of them here.
static HELD_KEY_ROUTES: std::sync::Mutex<BTreeMap<HidKey, bool>> =
    std::sync::Mutex::new(BTreeMap::new());
const VIRTUAL_BUTTON_FLAG: u32 = 1 << 16;
/// Keeps sends in the order of their HELD updates without holding HELD through the send.
/// Taken before HELD.
static SEND_ORDER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// uinput and UHID disappear with their last session descriptor. USB/IP
/// also has a kernel-side socket reference and needs an explicit shutdown.
pub fn remove_virtual_devices_at_host_end(_: std::time::Duration) {
    crate::process::end_seat();
    UsbipDriver::revoke();
}

/// Check the requested profile without opening a virtual device or changing the host.
pub fn check_controller(pad: &str) -> Result<()> {
    use butterpollo_input_policy::input_policy::{
        USBIP_DUALSENSE, USBIP_SWITCH2, VHF_AUTO, gamepad_profile,
    };
    let profile = gamepad_profile(pad);
    match profile {
        USBIP_DUALSENSE | USBIP_SWITCH2 => anyhow::ensure!(
            UsbipDriver::find().is_some(),
            "USB controllers need access to the Linux USB/IP virtual host controller"
        ),
        0 | VHF_AUTO => anyhow::ensure!(
            vgamepad::available(),
            "controllers need access to /dev/uinput or /dev/uhid in an active local session"
        ),
        _ => vgamepad::check_profile(profile)?,
    }
    Ok(())
}

pub fn capabilities(config: &butterpollo_config::config::Config) -> u32 {
    let pointing = !gamescope::reserved() && uinput::available();
    let usb = matches!(config.get("gamepad", "auto"), "usbip_ds5" | "usbip_switch2")
        && UsbipDriver::find().is_some();
    capabilities_with(config, pointing, vgamepad::hid_available(), usb)
}

fn capabilities_with(
    config: &butterpollo_config::config::Config,
    pointing: bool,
    hid: bool,
    usb: bool,
) -> u32 {
    let mut flags = 0;
    if pointing && config.boolean("mouse", true) {
        if config.boolean("native_pen_touch", true) {
            flags |= 1;
        }
        if config.boolean("native_touchpad", true) {
            flags |= 0x10 | 0x20;
        }
    }
    // Stock Moonlight gates both controller touch and motion on this bit. An
    // evdev-only Xbox pad cannot accept either kind of report.
    let motion = match config.get("gamepad", "auto") {
        "disabled" | "vhf_xbox" | "vhf_xbox_one" | "x360" | "vigem_x360" | "xinput_x360" => false,
        "usbip_ds5" | "usbip_switch2" => usb,
        _ => hid,
    };
    if motion && config.boolean("controller", true) {
        flags |= 2;
    }
    flags
}

/// A headless game has only its private keyboard and pointer. Never direct a
/// native touch surface to the login desktop as a substitute.
pub fn pointing_fallback() -> &'static str {
    if gamescope::reserved() {
        "Headless gamescope accepts mouse input. Use the client's mouse mode for touch, pen and touchpad gestures."
    } else {
        "Touch, pen and touchpad gestures use mouse mode. For native input, load the uinput module and give the host user access to /dev/uinput, then reconnect."
    }
}

const DEFAULT_SYNTHETIC_TAP_HOLD: Duration = Duration::from_millis(12);
const SYNTHETIC_TAP_THRESHOLD: Duration = Duration::from_millis(5);

struct DeferredKeyRelease {
    key: u32,
    flags: u8,
    due: Instant,
}

/// The parts of the Windows host's virtual input drivers its event code asks about.
mod virtual_hid {
    pub(super) fn qpc() -> i64 {
        (crate::os_helpers::qpc_ms() * 1000.) as i64
    }
}
mod virtual_route {
    use super::*;
    /// Every key a virtual keyboard has repeats in the desktop, as a real one's does; only then
    /// must the host not repeat it too.
    pub(super) fn is_vhf_keyboard_input(input: &KEYBDINPUT) -> bool {
        device::evdev_key(input).is_some()
    }
    pub(super) fn vhf_keyboard_event(input: &KEYBDINPUT) -> Option<(HidKey, bool)> {
        device::evdev_key(input).map(|code| {
            (
                HidKey::Consumer(code),
                input.dwFlags & KEYEVENTF_KEYUP == KEYBD_EVENT_FLAGS(0),
            )
        })
    }
}
/// The Windows host closes its driver handles here after the driver refused one.
mod vhf_input {
    pub(super) fn drop_dead_handles() {}
}

pub struct Injector {
    keys: BTreeSet<u32>,
    key_sources: BTreeMap<u32, u32>,
    /// When each held host key actually went down, to detect zero-gap synthetic taps.
    key_pressed_at: BTreeMap<u32, Instant>,
    /// Key releases deferred to maintain `synthetic_tap_hold`, in key-up arrival order.
    deferred_key_releases: VecDeque<DeferredKeyRelease>,
    synthetic_tap_hold: Duration,
    buttons: BTreeSet<u8>,
    /// Always empty: every button goes through one route.
    virtual_buttons: BTreeSet<u8>,
    /// Touches on their way to mouse input, with a mouse or trackpad touch profile.
    touch_profile: butterpollo_input_policy::touch_profile::TouchProfile,
    tap: butterpollo_input_policy::text_input::Tap,
    tapped: fn([i32; 2]),
    touch: touch_pen::Touch,
    pen: touch_pen::Pen,
    gamepads: Option<std::sync::Arc<GamepadThread>>,
    gamepad_profile: u16,
    feedback_waker: Option<std::sync::Arc<std::net::UdpSocket>>,
    rect: Option<RECT>,
    policy: butterpollo_input_policy::input_policy::Policy,
    /// Keys go out as a virtual keyboard's, which the desktop repeats. Tests use none, as on
    /// Windows.
    vhf_keyboard: bool,
    layout: Option<crate::keylayout::Layout>,
    next_layout: Option<crate::keylayout::Layout>,
    key_flags: BTreeMap<u32, u8>,
    repeat: Option<(u32, u8, u8, std::time::Instant)>,
    repeat_stack: Vec<(u32, u8, u8, std::time::Instant)>,
    scroll: [i32; 2],
    haptics: bool,
    output: String,
    stream: Option<(u32, u32)>,
    resizing: bool,
    rect_read: std::time::Instant,
    lookup: Option<Lookup>,
    window_lookup: Option<WindowLookup>,
    /// Configured keyboard and mouse permissions while a captured window is missing.
    paused_input: Option<(bool, bool)>,
    virtual_screen: Option<RECT>,
    display_warned: Option<std::time::Instant>,
    absolute: bool,
    /// Embedded Wayland cursors have no independent coordinates. The address of
    /// a tap is still known after an absolute mouse move.
    absolute_at: Option<POINT>,
    left_release: Option<std::time::Instant>,
    left_release_virtual: bool,
    pending: Pending,
    #[cfg(test)]
    inject: fn(&[INPUT]) -> usize,
    warnings: std::sync::Arc<butterpollo_session::session::Warnings>,
    /// The virtual touchpad, plugged with its first packet.
    touchpad: Option<touch_pen::Touchpad>,
    touchpad_refused: bool,
    guide_hotkey: butterpollo_input_policy::guide_hotkey::GuideHotkeyState,
    client_controller_allowed: bool,
    /// Keeps the shared keyboard and mouse plugged while any stream has input.
    devices: Option<device::Lease>,
    /// Keeps the route reserved even with only gamepads or a failed EIS handshake.
    game: Option<gamescope::Session>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum MouseRoute {
    #[default]
    Auto,
    Injection,
    Virtual,
}

/// Keyboard and mouse input of one pass of the control loop, written in one go.
#[derive(Default)]
struct Pending {
    inputs: Vec<INPUT>,
    routes: Vec<MouseRoute>,
    clicks: Vec<bool>,
    /// Each event's end in `inputs`, and its press if it is one.
    events: Vec<(usize, Option<Press>)>,
    /// Why events of the pass failed.
    errors: Vec<anyhow::Error>,
    /// Reusable scratch buffer for gamepad/motion/arrival events batched in one pass.
    pad_batch: Vec<Event>,
}
impl Pending {
    fn sync_routes(&mut self) {
        if self.inputs.is_empty() {
            self.routes.clear();
        }
    }
    fn push_auto(&mut self, input: INPUT) {
        self.sync_routes();
        self.inputs.push(input);
        self.routes.push(MouseRoute::Auto);
    }
    fn push_routed(&mut self, input: INPUT, route: MouseRoute) {
        self.sync_routes();
        self.inputs.push(input);
        self.routes.push(route);
    }
}

/// A key or button press, recorded as held once the device took it.
struct Press {
    keyboard: bool,
    id: u32,
    /// Unmapped keyboard identity; unused for mouse presses.
    source: u32,
    flags: u8,
    /// Whether it was counted in HELD, to count it out if it is refused.
    counted: bool,
    /// The modifiers pressed around a key that repeats.
    repeat: Option<u8>,
    /// The key meant for the virtual keyboard, which repeats what it takes by itself.
    virtual_key: Option<HidKey>,
}

impl Injector {
    pub fn new(output: &str, profile: &str) -> Result<Self> {
        Self::new_options(
            output,
            profile,
            &butterpollo_config::config::Config::default(),
        )
    }
    pub fn new_options(
        output: &str,
        profile: &str,
        config: &butterpollo_config::config::Config,
    ) -> Result<Self> {
        Self::new_options_reported(output, profile, config, Default::default())
    }
    pub fn new_options_reported(
        output: &str,
        profile: &str,
        config: &butterpollo_config::config::Config,
        warnings: std::sync::Arc<butterpollo_session::session::Warnings>,
    ) -> Result<Self> {
        let game = gamescope::current()?;
        if output == gamescope::OUTPUT && game.is_none() {
            bail!("the requested game is no longer available");
        }
        let game_rect = game.as_ref().map(|g| RECT {
            left: 0,
            top: 0,
            right: g.width as i32,
            bottom: g.height as i32,
        });
        let profile = gamepad_profile(profile);
        let policy = butterpollo_input_policy::input_policy::Policy::resolve(config)?;
        // The desktop needs a moment to open a new device, so it is plugged before the first
        // event and not by it.
        let devices = if (policy.keyboard || policy.mouse) && !cfg!(test) {
            match device::acquire(game.as_ref()) {
                Ok(lease) => {
                    warnings.clear("input_devices");
                    Some(lease)
                }
                Err(error) => {
                    warnings.set(
                        "input_devices",
                        format!("Keyboard and mouse input is unavailable: {error:#}"),
                    );
                    None
                }
            }
        } else {
            None
        };
        let mut injector = Self {
            keys: BTreeSet::new(),
            key_sources: BTreeMap::new(),
            key_pressed_at: BTreeMap::new(),
            deferred_key_releases: VecDeque::new(),
            synthetic_tap_hold: if cfg!(test) {
                Duration::ZERO
            } else {
                DEFAULT_SYNTHETIC_TAP_HOLD
            },
            buttons: BTreeSet::new(),
            virtual_buttons: BTreeSet::new(),
            touch_profile: Default::default(),
            tap: Default::default(),
            tapped: crate::text_focus::tapped,
            touch: Default::default(),
            pen: Default::default(),
            gamepads: None,
            gamepad_profile: profile,
            feedback_waker: None,
            policy,
            layout: None,
            next_layout: None,
            key_flags: BTreeMap::new(),
            repeat: None,
            repeat_stack: Vec::new(),
            scroll: [0; 2],
            haptics: true,
            rect: game_rect,
            output: output.to_owned(),
            stream: None,
            resizing: false,
            rect_read: std::time::Instant::now(),
            lookup: None,
            window_lookup: None,
            paused_input: None,
            virtual_screen: game_rect,
            display_warned: None,
            absolute: false,
            absolute_at: None,
            left_release: None,
            left_release_virtual: false,
            pending: Pending::default(),
            #[cfg(test)]
            inject: |_| 0,
            warnings,
            touchpad: None,
            touchpad_refused: false,
            guide_hotkey: Default::default(),
            client_controller_allowed: true,
            vhf_keyboard: true,
            devices,
            game,
        };
        if injector.game.is_some() {
            return Ok(injector);
        }
        if injector.policy.mouse
            && injector.policy.native_pen_touch
            && !cfg!(test)
            && uinput::available()
        {
            for (device, code, ready) in [
                ("Touch screen", "input_touch", injector.touch.prepare()),
                ("Pen", "input_pen", injector.pen.prepare()),
            ] {
                match ready {
                    Ok(()) => injector.warnings.clear(code),
                    Err(error) => injector.warnings.set(code, format!("{device} unavailable ({error:#}). Use mouse mode or reconnect after checking /dev/uinput access.")),
                };
            }
        }
        injector.resolve_rect();
        Ok(injector)
    }
    fn delivery(&self, inputs: &[INPUT]) -> (usize, Option<String>) {
        if let Some(devices) = &self.devices {
            let (sent, result) = devices.inject(inputs);
            return (
                sent,
                result
                    .err()
                    .map(|error| format!("Linux input injection failed: {error:#}")),
            );
        }
        #[cfg(test)]
        let sent = (self.inject)(inputs);
        #[cfg(not(test))]
        let sent = 0;
        (
            sent,
            (sent < inputs.len())
                .then(|| "Linux input injection failed: no keyboard or mouse available".into()),
        )
    }
    fn virtual_mouse_ready(&self) -> bool {
        false
    }
    fn virtual_keyboard_ready(&self) -> bool {
        self.vhf_keyboard && !cfg!(test)
    }
    /// The Windows host wakes a hidden cursor here; compositors show theirs again on motion.
    pub fn note_client_cursor_enabled(&self) {}
    /// Updates whether the paired client/guest holds Controllers permission (`1 << 8`).
    /// If permission is revoked while `guide_button_hotkey` is held, releases Guide cleanly.
    pub fn set_client_controller_allowed(&mut self, allowed: bool) {
        self.client_controller_allowed = allowed;
        if !allowed
            && self.guide_hotkey.release()
            && let Some(gamepads) = &self.gamepads
        {
            gamepads.set_guide_override(false);
        }
    }
    /// The keyboard layout keys the client did not normalize go with (None: the host's).
    /// It takes over at [`Self::follow_keyboard_layout`].
    pub fn set_keyboard_layout(&mut self, layout: Option<crate::keylayout::Layout>) {
        self.next_layout = layout;
    }
    /// Each pass: the layout set last takes over once no key is held, so a release sends
    /// its press's scan code.
    pub fn follow_keyboard_layout(&mut self) {
        let klid = |layout: &Option<crate::keylayout::Layout>| layout.as_ref().map(|l| l.klid());
        if self.keys.is_empty() && klid(&self.layout) != klid(&self.next_layout) {
            self.layout = self.next_layout.clone();
            tracing::info!(layout = ?self.layout, "keys follow a keyboard layout");
        }
    }
    pub fn flush_virtual_left_release(&mut self) -> Result<()> {
        Ok(())
    }
    /// While Quick Suspend freezes the game, clears pending key repeats and releases any due
    /// deferred left-button click.
    pub fn flush_suspended(&mut self) -> Result<()> {
        self.repeat = None;
        self.repeat_stack.clear();
        let mut first = None;
        if self
            .left_release
            .is_some_and(|due| std::time::Instant::now() >= due)
            && let Err(error) = self.release_deferred_left(false)
        {
            first.get_or_insert(error);
        }
        if let Err(error) = self.release_due_deferred_keys() {
            first.get_or_insert(error);
        }
        first.map_or(Ok(()), Err)
    }
    pub fn refresh(&mut self) -> Result<()> {
        if self.game.is_some() {
            let result = self.due();
            if let Some(devices) = &self.devices {
                devices.refresh()?;
            }
            return result;
        }
        self.refresh_rect();
        self.due()
    }
    fn flush_and_sync(&mut self) {
        let order = SEND_ORDER.lock().unwrap();
        self.flush_and_sync_locked(&order);
    }
    fn flush_and_sync_locked(&mut self, order: &std::sync::MutexGuard<'_, ()>) {
        self.flush_locked(order);
        self.pending.sync_routes();
    }
    fn release_button_locked(
        &self,
        order: &std::sync::MutexGuard<'_, ()>,
        button: u8,
        teardown: bool,
    ) -> Result<()> {
        let (id, up) = (u32::from(button), Self::button(button, false));
        if teardown {
            self.release_owned_locked(order, false, id, up)
        } else {
            self.held_locked(order, false, id, false, true, up)
        }
    }
    fn with_forced_route<R>(&self, _route: MouseRoute, f: impl FnOnce() -> R) -> R {
        f()
    }
    fn release_deferred_left(&mut self, teardown: bool) -> Result<()> {
        let order = SEND_ORDER.lock().unwrap();
        self.release_deferred_left_locked(&order, teardown)
    }
    fn release_deferred_left_locked(
        &mut self,
        order: &std::sync::MutexGuard<'_, ()>,
        teardown: bool,
    ) -> Result<()> {
        if self.left_release.take().is_none() {
            return Ok(());
        }
        self.left_release_virtual = false;
        self.release_button_locked(order, 1, teardown)
    }
    /// The controllers' thread, started here when the injector has none yet: making an
    /// injector starts no thread a controller session's would replace at once.
    fn gamepads(&mut self) -> std::io::Result<&std::sync::Arc<GamepadThread>> {
        if self.gamepads.is_none() {
            let gamepads = GamepadThread::new(
                self.gamepad_profile,
                self.policy.clone(),
                self.warnings.clone(),
            )?;
            if let Some(waker) = &self.feedback_waker {
                gamepads.set_feedback_waker(waker.clone());
            }
            if !self.haptics {
                gamepads.set_haptics(false);
            }
            self.gamepads = Some(std::sync::Arc::new(gamepads));
        }
        Ok(self.gamepads.as_ref().expect("started above"))
    }
    /// Feedback and motion-sensor requests from the virtual gamepads for the
    /// client, collected since the last call.
    pub fn controller_audio(&self, id: u16, kind: u16, payload: &[u8]) {
        if let Some(gamepads) = &self.gamepads {
            gamepads.audio(id, kind, payload);
        }
    }
    pub fn controller_audio_ready(&self, id: u16) -> bool {
        self.gamepads
            .as_ref()
            .is_some_and(|gamepads| gamepads.controller_audio_ready(id))
    }
    pub fn gamepad_reports(&self) -> impl Iterator<Item = PadReport> + '_ {
        self.gamepads.iter().flat_map(|gamepads| gamepads.reports())
    }
    /// Wake the control socket wait when a device posts feedback. The socket
    /// must be connected and nonblocking before accepting controller input.
    pub fn set_feedback_waker(&mut self, waker: std::sync::Arc<std::net::UdpSocket>) {
        if let Some(gamepads) = &self.gamepads {
            gamepads.set_feedback_waker(waker.clone());
        }
        self.feedback_waker = Some(waker);
    }
    pub fn feedback_allowed(&self, kind: u16) -> bool {
        // 0x5504: Steam Controller haptics, withheld like rumble; its
        // settings (0x5505) are not feedback a player feels.
        !matches!(kind, 0x010b | 0x5500 | 0x5503 | 0x5504 | 0x5601)
            || (self.policy.forward_rumble && self.haptics)
    }
    /// The device worker keeps ownership of its slots until unplug completes.
    /// Disconnecting a peer must not wait for it on the control thread.
    pub fn use_gamepads(&mut self, gamepads: std::sync::Arc<GamepadThread>) {
        if let Some(own) = self.gamepads.take() {
            drop(own.stop());
        }
        gamepads.activate();
        if let Some(waker) = &self.feedback_waker {
            gamepads.set_feedback_waker(waker.clone());
        }
        if !self.haptics {
            gamepads.set_haptics(false);
        }
        self.gamepads = Some(gamepads);
    }
    pub fn detach_gamepads(&mut self) {
        if let Some(gamepads) = &self.gamepads {
            gamepads.park();
            if std::sync::Arc::strong_count(gamepads) == 1 {
                drop(gamepads.stop());
            }
        }
    }
    /// Lets go of the mouse buttons, deferred left click, touches, pen and touchpad this
    /// injector holds while keeping its held keyboard keys and controllers.
    pub fn release_mouse(&mut self) {
        if let Err(error) = self.release_pointers_with(false) {
            tracing::warn!(%error, "mouse release incomplete");
        }
    }
    /// Lets go of the keys, mouse buttons and touches this injector holds and keeps its
    /// controllers: used when a guest loses keyboard-and-mouse permission.
    pub fn release_keyboard_mouse(&mut self) {
        if let Err(error) = self.release_pointers_with(true) {
            tracing::warn!(%error, "keyboard and mouse release incomplete");
        }
    }
    pub fn release_all(&mut self) {
        if let Some(gamepads) = &self.gamepads {
            gamepads.release_all();
        }
        if let Err(error) = self.release_pointers_with(true) {
            tracing::warn!(%error, "input cleanup incomplete");
        }
    }
    fn release_pointers(&mut self) -> Result<()> {
        self.release_pointers_with(true)
    }
    fn release_pointers_with(&mut self, release_keys: bool) -> Result<()> {
        self.flush_and_sync();
        let mut failures: Vec<_> = std::mem::take(&mut self.pending.errors)
            .into_iter()
            .map(|error| format!("pending input: {error:#}"))
            .collect();
        let mut keep = |what: &str, result: Result<()>| {
            if let Err(error) = result {
                failures.push(format!("{what}: {error:#}"));
            }
        };
        self.scroll = [0; 2];
        if release_keys {
            self.repeat = None;
            self.repeat_stack.clear();
            // Every deferred key is still in `self.keys` and `HELD` and is released below.
            self.deferred_key_releases.clear();
            self.key_pressed_at.clear();
            if self.guide_hotkey.release()
                && let Some(gamepads) = &self.gamepads
            {
                gamepads.set_guide_override(false);
            }
        }
        // The buttons a touch held are released below with the rest.
        self.tap.cancel();
        self.touch_profile = Default::default();
        if self.left_release.is_some() {
            keep("deferred left button", self.release_deferred_left(true));
        }
        if release_keys {
            for key in &self.keys {
                keep(
                    &format!("key {key}"),
                    self.release_owned(
                        true,
                        *key,
                        self.key_scan(*key, false, self.key_flags.get(key).copied().unwrap_or(0)),
                    ),
                );
            }
        }
        {
            let order = SEND_ORDER.lock().unwrap();
            for &button in &self.buttons {
                keep(
                    &format!("mouse button {button}"),
                    self.release_button_locked(&order, button, true),
                );
            }
        }
        keep("touch contacts", self.cancel_touches());
        keep("pen", self.pen.cancel());
        if let Some(pad) = &mut self.touchpad {
            keep("touchpad", pad.release());
        }
        if release_keys {
            self.keys.clear();
            self.key_sources.clear();
            self.key_flags.clear();
        }
        self.buttons.clear();
        if !failures.is_empty() {
            bail!("{}", failures.join("; "));
        }
        Ok(())
    }
}

impl Drop for Injector {
    fn drop(&mut self) {
        if let Err(error) = self.release_pointers() {
            tracing::warn!(%error, "input cleanup incomplete during teardown");
        }
    }
}

#[cfg(test)]
use display_rect::{
    RECT_INTERVAL, WINDOW_RECT_INTERVAL, current_rect, cursor_in_stream, display_rect,
    rect_interval, reread_rect,
};
#[cfg(test)]
#[path = "../../../windows/io/src/input/tests.rs"]
mod tests;
