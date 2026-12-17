//! First-party UMDF2 VHF virtual keyboard, relative/absolute mouse, and Windows
//! Precision Touchpad host client (`rubylight-vgamepad-proto` IOCTLs `0x820..=0x829`).
//!
//! When the Rubylight VHF driver is installed and advertises `VIRTUAL_KEYBOARD`,
//! `VIRTUAL_MOUSE`, and `VIRTUAL_TOUCHPAD` in `IOCTL_QUERY_INFO`, input flows
//! directly through hardware-origin VHF HID children without requiring `usbip-win2`.
//! When the driver is absent, disabled, or an older build without these bits, every
//! caller falls back cleanly to `usbip-win2` / `SendInput`.

use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU32, Ordering},
};
use std::time::{Duration, Instant};

use butterpollo_input_policy::{
    hid_keymap::HidKey,
    virtual_hid::{Contact, MAX_CONTACTS},
};
use rubylight_vgamepad_proto::protocol::{
    IOCTL_QUERY_INFO, IOCTL_VHID_CLOSE_KEYBOARD, IOCTL_VHID_CLOSE_MOUSE, IOCTL_VHID_CLOSE_TOUCHPAD,
    IOCTL_VHID_OPEN_KEYBOARD, IOCTL_VHID_OPEN_MOUSE, IOCTL_VHID_OPEN_TOUCHPAD,
    IOCTL_VHID_QUERY_TOUCHPAD, IOCTL_VHID_SUBMIT_KEYBOARD, IOCTL_VHID_SUBMIT_MOUSE,
    IOCTL_VHID_SUBMIT_TOUCHPAD, PROTOCOL_VERSION, QueryInfoRequest, QueryInfoResponse,
    RequestHeader, VhidKeyboardSubmitRequest, VhidMouseSubmitRequest, VhidOpenTouchpadRequest,
    VhidSimpleRequest, VhidTouchpadContact, VhidTouchpadStatusResponse, VhidTouchpadSubmitRequest,
    feature_mask, vhid_mouse_flags,
};
use windows::Win32::Foundation::{
    CloseHandle, E_HANDLE, ERROR_DEVICE_REMOVED, ERROR_DRIVER_PROCESS_TERMINATED, HANDLE,
};
use windows::Win32::System::IO::DeviceIoControl;

use super::{
    gamepad_backend::VHF_INTERFACE,
    open_interface,
    virtual_hid::{Availability, Op},
};

/// How long a negative probe or failed open is cached before retrying the driver.
const RETRY: Duration = Duration::from_secs(5);
/// Grace window for mid-stream VHF touchpad PnP restarts (e.g. sleep/resume).
const TOUCHPAD_RECOVERY_GRACE: Duration = Duration::from_secs(3);
/// Retry interval during mid-stream VHF touchpad recovery so SetupAPI is not hammered per frame.
const TOUCHPAD_RECOVERY_RETRY: Duration = Duration::from_millis(250);
/// Matches `rubylight-vgamepad` `MAX_TOTAL_DELTA` (`32_767 * 4`) so coalesced relative deltas
/// never alter driver clamping behavior.
const MAX_COALESCED_MOUSE_DELTA: i32 = 32_767 * 4;

struct ProbeCache {
    checked_at: Option<Instant>,
    features: u32,
}

static PROBE_CACHE: Mutex<ProbeCache> = Mutex::new(ProbeCache {
    checked_at: None,
    features: 0,
});
static CACHED_FEATURES: AtomicU32 = AtomicU32::new(0);

/// Sends one `METHOD_BUFFERED` IOCTL to a `rubylight-vgamepad` device handle.
fn ioctl(
    handle: HANDLE,
    code: u32,
    input: &[u8],
    out_len: usize,
) -> windows::core::Result<Vec<u8>> {
    let mut out = vec![0u8; out_len];
    let mut returned = 0u32;
    // SAFETY: `handle` is an open VHF control handle; `input` and `out` are valid buffers
    // for their lengths and `returned` is a valid stack out-parameter.
    unsafe {
        DeviceIoControl(
            handle,
            code,
            (!input.is_empty()).then_some(input.as_ptr().cast()),
            input.len() as u32,
            (!out.is_empty()).then_some(out.as_mut_ptr().cast()),
            out.len() as u32,
            Some(&mut returned),
            None,
        )?;
    }
    out.truncate(returned as usize);
    Ok(out)
}

/// Queries `available_features` from the installed VHF driver, returning `0` when
/// the driver is absent, incompatible, or predates the VHF HID input endpoints.
pub fn available_features_cached() -> u32 {
    if cfg!(test) {
        return 0;
    }
    let fast = CACHED_FEATURES.load(Ordering::Acquire);
    if fast != 0 {
        return fast;
    }
    let mut cache = PROBE_CACHE.lock().unwrap();
    if let Some(at) = cache.checked_at
        && at.elapsed() < RETRY
    {
        return cache.features;
    }
    let features = probe_driver_features();
    cache.checked_at = Some(Instant::now());
    cache.features = features;
    CACHED_FEATURES.store(features, Ordering::Release);
    features
}

fn invalidate_probe_cache() {
    CACHED_FEATURES.store(0, Ordering::Release);
    if let Ok(mut cache) = PROBE_CACHE.lock() {
        cache.checked_at = None;
        cache.features = 0;
    }
}

fn probe_driver_features() -> u32 {
    let Ok(handle) = open_interface(VHF_INTERFACE) else {
        return 0;
    };
    let req = QueryInfoRequest::new().to_bytes();
    let res = ioctl(handle, IOCTL_QUERY_INFO, &req, QueryInfoResponse::WIRE_SIZE);
    // SAFETY: `handle` was opened above and is no longer used after close.
    let _ = unsafe { CloseHandle(handle) };
    let Ok(bytes) = res else {
        return 0;
    };
    let Some(info) = QueryInfoResponse::from_bytes(&bytes) else {
        return 0;
    };
    if info.header.version != PROTOCOL_VERSION {
        return 0;
    }
    info.available_features
}

pub fn touchpad_available() -> bool {
    available_features_cached() & feature_mask::VIRTUAL_TOUCHPAD != 0
}

struct OwnedHandle(HANDLE);
// SAFETY: Win32 file handles are process-wide kernel handles safe to send/use under a Mutex.
unsafe impl Send for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: `self.0` is exclusively owned by `OwnedHandle` and closed once on drop.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn open_verified_handle(required_feature: u32) -> Result<OwnedHandle, Availability> {
    let handle = match open_interface(VHF_INTERFACE) {
        Ok(h) => OwnedHandle(h),
        Err(_) => return Err(Availability::NoDriver),
    };
    let req = QueryInfoRequest::new().to_bytes();
    let Ok(bytes) = ioctl(
        handle.0,
        IOCTL_QUERY_INFO,
        &req,
        QueryInfoResponse::WIRE_SIZE,
    ) else {
        return Err(Availability::Failed("VHF driver query failed".into()));
    };
    let Some(info) = QueryInfoResponse::from_bytes(&bytes) else {
        return Err(Availability::Failed(
            "VHF driver returned malformed query info".into(),
        ));
    };
    if info.header.version != PROTOCOL_VERSION {
        return Err(Availability::NoDriver);
    }
    if info.available_features & required_feature == 0 {
        return Err(Availability::NoDriver);
    }
    Ok(handle)
}

fn is_handle_lost(err: &windows::core::Error) -> bool {
    err.code() == E_HANDLE
        || err.code() == ERROR_DEVICE_REMOVED.to_hresult()
        || err.code() == ERROR_DRIVER_PROCESS_TERMINATED.to_hresult()
}

/// Closes any open keyboard, mouse, and Precision Touchpad handles to
/// `Rubylight Virtual Gamepad` without issuing IOCTLs (#310). Called when the
/// gamepad driver's UMDF host crashes or refuses its handle so no stale
/// sibling handles hold `Root\RubylightVirtualGamepad` open while Windows PnP
/// restarts the devnode.
pub(crate) fn drop_dead_handles() {
    let mut dropped = 0u8;
    if VHF_KEYBOARD.drop_dead_handle() {
        dropped += 1;
    }
    if VHF_MOUSE.drop_dead_handle() {
        dropped += 1;
    }
    if VHF_TOUCHPAD.drop_dead_handle() {
        dropped += 1;
    }
    invalidate_probe_cache();
    if dropped > 0 {
        tracing::info!(
            handles = dropped,
            "dropped stale VHF input handles before virtual gamepad driver recovery"
        );
    }
}

// ── Shared VHF Keyboard Slot ─────────────────────────────────────────────────

struct KeyboardInner {
    users: usize,
    handle: Option<OwnedHandle>,
    failed_at: Option<Instant>,
}

pub struct VhfKeyboardSlot {
    inner: Mutex<KeyboardInner>,
    ready: AtomicBool,
}

pub static VHF_KEYBOARD: VhfKeyboardSlot = VhfKeyboardSlot {
    inner: Mutex::new(KeyboardInner {
        users: 0,
        handle: None,
        failed_at: None,
    }),
    ready: AtomicBool::new(false),
};

impl VhfKeyboardSlot {
    pub fn ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    pub fn acquire(&self) -> bool {
        if cfg!(test) {
            return false;
        }
        let mut inner = self.inner.lock().unwrap();
        if inner.handle.is_some() {
            inner.users += 1;
            self.ready.store(true, Ordering::Release);
            return true;
        }
        if inner.failed_at.is_some_and(|at| at.elapsed() < RETRY) {
            return false;
        }
        match open_verified_handle(feature_mask::VIRTUAL_KEYBOARD) {
            Ok(handle) => {
                let open_req = VhidSimpleRequest::new().to_bytes();
                if let Err(err) = ioctl(handle.0, IOCTL_VHID_OPEN_KEYBOARD, &open_req, 0) {
                    tracing::warn!(%err, "VHF virtual keyboard open failed; falling back to SendInput");
                    inner.failed_at = Some(Instant::now());
                    self.ready.store(false, Ordering::Release);
                    return false;
                }
                tracing::info!("first-party VHF virtual keyboard ready");
                inner.users += 1;
                inner.handle = Some(handle);
                inner.failed_at = None;
                self.ready.store(true, Ordering::Release);
                true
            }
            Err(_) => {
                inner.failed_at = Some(Instant::now());
                self.ready.store(false, Ordering::Release);
                false
            }
        }
    }

    pub fn release(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.users = inner.users.saturating_sub(1);
        if inner.users > 0 {
            return;
        }
        self.ready.store(false, Ordering::Release);
        if let Some(handle) = inner.handle.take() {
            let rel = VhidKeyboardSubmitRequest::release_all().to_bytes();
            let _ = ioctl(handle.0, IOCTL_VHID_SUBMIT_KEYBOARD, &rel, 0);
            let close = VhidSimpleRequest::new().to_bytes();
            let _ = ioctl(handle.0, IOCTL_VHID_CLOSE_KEYBOARD, &close, 0);
            drop(handle);
            tracing::info!("first-party VHF virtual keyboard closed");
        }
    }

    pub fn submit_key(&self, key: HidKey, pressed: bool) -> bool {
        if !self.ready() {
            return false;
        }
        let req = match key {
            HidKey::Keyboard(usage) => VhidKeyboardSubmitRequest::key(usage, pressed),
            HidKey::Consumer(usage) => VhidKeyboardSubmitRequest::consumer(usage, pressed),
        };
        self.send_request(&req)
    }

    pub fn release_all(&self) -> bool {
        if !self.ready() {
            return false;
        }
        self.send_request(&VhidKeyboardSubmitRequest::release_all())
    }

    fn drop_dead_handle(&self) -> bool {
        let mut inner = self.inner.lock().unwrap();
        self.ready.store(false, Ordering::Release);
        inner.failed_at = None;
        inner.handle.take().is_some()
    }

    fn send_request(&self, req: &VhidKeyboardSubmitRequest) -> bool {
        let mut inner = self.inner.lock().unwrap();
        let Some(handle) = inner.handle.as_ref() else {
            self.ready.store(false, Ordering::Release);
            return false;
        };
        let bytes = req.to_bytes();
        match ioctl(handle.0, IOCTL_VHID_SUBMIT_KEYBOARD, &bytes, 0) {
            Ok(_) => true,
            Err(err) => {
                if is_handle_lost(&err) {
                    invalidate_probe_cache();
                }
                tracing::warn!(%err, "VHF virtual keyboard submit failed; falling back to SendInput");
                inner.handle = None;
                inner.failed_at = Some(Instant::now());
                self.ready.store(false, Ordering::Release);
                false
            }
        }
    }
}

// ── Shared VHF Mouse Slot ────────────────────────────────────────────────────

struct MouseInner {
    users: usize,
    handle: Option<OwnedHandle>,
    failed_at: Option<Instant>,
}

pub struct VhfMouseSlot {
    inner: Mutex<MouseInner>,
    ready: AtomicBool,
}

pub static VHF_MOUSE: VhfMouseSlot = VhfMouseSlot {
    inner: Mutex::new(MouseInner {
        users: 0,
        handle: None,
        failed_at: None,
    }),
    ready: AtomicBool::new(false),
};

impl VhfMouseSlot {
    pub fn ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    pub fn acquire(&self) -> Availability {
        if cfg!(test) {
            return Availability::NoDriver;
        }
        let mut inner = self.inner.lock().unwrap();
        if inner.handle.is_some() {
            inner.users += 1;
            self.ready.store(true, Ordering::Release);
            return Availability::Ready;
        }
        if inner.failed_at.is_some_and(|at| at.elapsed() < RETRY) {
            return Availability::NoDriver;
        }
        match open_verified_handle(feature_mask::VIRTUAL_MOUSE) {
            Ok(handle) => {
                let open_req = VhidSimpleRequest::new().to_bytes();
                if let Err(err) = ioctl(handle.0, IOCTL_VHID_OPEN_MOUSE, &open_req, 0) {
                    let msg = format!("VHF virtual mouse open failed: {err}");
                    tracing::warn!("{msg}");
                    inner.failed_at = Some(Instant::now());
                    self.ready.store(false, Ordering::Release);
                    return Availability::Failed(msg);
                }
                tracing::info!("first-party VHF virtual mouse ready");
                inner.users += 1;
                inner.handle = Some(handle);
                inner.failed_at = None;
                self.ready.store(true, Ordering::Release);
                Availability::Ready
            }
            Err(avail) => {
                inner.failed_at = Some(Instant::now());
                self.ready.store(false, Ordering::Release);
                avail
            }
        }
    }

    pub fn release(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.users = inner.users.saturating_sub(1);
        if inner.users > 0 {
            return;
        }
        self.ready.store(false, Ordering::Release);
        if let Some(handle) = inner.handle.take() {
            let rel = VhidMouseSubmitRequest::release_all().to_bytes();
            let _ = ioctl(handle.0, IOCTL_VHID_SUBMIT_MOUSE, &rel, 0);
            let close = VhidSimpleRequest::new().to_bytes();
            let _ = ioctl(handle.0, IOCTL_VHID_CLOSE_MOUSE, &close, 0);
            drop(handle);
            tracing::info!("first-party VHF virtual mouse closed");
        }
    }

    /// Coalesces compatible consecutive mouse operations into as few
    /// `IOCTL_VHID_SUBMIT_MOUSE` requests as possible and returns how many leading `Op`s
    /// succeeded before any failure.
    pub fn apply(&self, ops: &[Op]) -> usize {
        if ops.is_empty() {
            return 0;
        }
        if !self.ready() {
            return 0;
        }
        let mut inner = self.inner.lock().unwrap();
        let Some(handle) = inner.handle.as_ref() else {
            self.ready.store(false, Ordering::Release);
            return 0;
        };
        let mut applied = 0usize;
        while let Some((req, count)) = next_mouse_request(&ops[applied..]) {
            let bytes = req.to_bytes();
            if let Err(err) = ioctl(handle.0, IOCTL_VHID_SUBMIT_MOUSE, &bytes, 0) {
                if is_handle_lost(&err) {
                    invalidate_probe_cache();
                }
                tracing::warn!(%err, applied, "VHF virtual mouse submit failed; falling back");
                inner.handle = None;
                inner.failed_at = Some(Instant::now());
                self.ready.store(false, Ordering::Release);
                return applied;
            }
            applied += count;
        }
        applied
    }

    pub fn wake_cursor(&self) -> bool {
        if !self.ready() {
            return false;
        }
        let mut inner = self.inner.lock().unwrap();
        let Some(handle) = inner.handle.as_ref() else {
            self.ready.store(false, Ordering::Release);
            return false;
        };
        let bytes = VhidMouseSubmitRequest::wake_cursor().to_bytes();
        match ioctl(handle.0, IOCTL_VHID_SUBMIT_MOUSE, &bytes, 0) {
            Ok(_) => true,
            Err(err) => {
                if is_handle_lost(&err) {
                    invalidate_probe_cache();
                }
                inner.handle = None;
                inner.failed_at = Some(Instant::now());
                self.ready.store(false, Ordering::Release);
                false
            }
        }
    }

    fn drop_dead_handle(&self) -> bool {
        let mut inner = self.inner.lock().unwrap();
        self.ready.store(false, Ordering::Release);
        inner.failed_at = None;
        inner.handle.take().is_some()
    }
}

// ── Shared VHF Precision Touchpad Slot ───────────────────────────────────────

struct TouchpadInner {
    users: usize,
    handle: Option<OwnedHandle>,
    epoch: Option<Instant>,
    failed_at: Option<Instant>,
    lost_at: Option<Instant>,
    confirmed_active: bool,
}

pub struct VhfTouchpadSlot {
    inner: Mutex<TouchpadInner>,
    ready: AtomicBool,
}

pub static VHF_TOUCHPAD: VhfTouchpadSlot = VhfTouchpadSlot {
    inner: Mutex::new(TouchpadInner {
        users: 0,
        handle: None,
        epoch: None,
        failed_at: None,
        lost_at: None,
        confirmed_active: false,
    }),
    ready: AtomicBool::new(false),
};

fn within_coalesce_limit(delta: i32) -> bool {
    delta.unsigned_abs() <= MAX_COALESCED_MOUSE_DELTA as u32
}

/// Packs a leading prefix of `ops` into one `VhidMouseSubmitRequest` while respecting the
/// driver's fixed flag evaluation order (`BUTTON` -> `ABSOLUTE`/`RELATIVE` -> `WHEEL` -> `PAN`)
/// and shared `(x, y)` field constraint between `ABSOLUTE` and `RELATIVE`.
fn next_mouse_request(ops: &[Op]) -> Option<(VhidMouseSubmitRequest, usize)> {
    if ops.is_empty() {
        return None;
    }
    let mut req = VhidMouseSubmitRequest {
        header: RequestHeader::new(VhidMouseSubmitRequest::WIRE_SIZE as u32),
        ..Default::default()
    };
    let mut stage = 0u8;
    let mut used = 0usize;
    for op in ops {
        match *op {
            Op::Button(bit, down) => {
                if req.flags != 0 {
                    break;
                }
                req.flags |= vhid_mouse_flags::BUTTON;
                req.button_bit = bit;
                req.button_down = u8::from(down);
                stage = 1;
            }
            Op::Absolute(x, y) => {
                if stage > 1 || (req.flags & vhid_mouse_flags::ABSOLUTE) != 0 {
                    break;
                }
                req.flags |= vhid_mouse_flags::ABSOLUTE;
                req.x = i32::from(x);
                req.y = i32::from(y);
                stage = 2;
            }
            Op::Motion(dx, dy) => {
                if stage > 2 || (req.flags & vhid_mouse_flags::ABSOLUTE) != 0 {
                    break;
                }
                if (req.flags & vhid_mouse_flags::RELATIVE) == 0 {
                    req.flags |= vhid_mouse_flags::RELATIVE;
                    req.x = dx;
                    req.y = dy;
                } else {
                    if !within_coalesce_limit(req.x)
                        || !within_coalesce_limit(req.y)
                        || !within_coalesce_limit(dx)
                        || !within_coalesce_limit(dy)
                    {
                        break;
                    }
                    let (Some(nx), Some(ny)) = (req.x.checked_add(dx), req.y.checked_add(dy))
                    else {
                        break;
                    };
                    if !within_coalesce_limit(nx) || !within_coalesce_limit(ny) {
                        break;
                    }
                    req.x = nx;
                    req.y = ny;
                }
                stage = 2;
            }
            Op::Scroll(amount, false) => {
                if stage > 3 {
                    break;
                }
                if (req.flags & vhid_mouse_flags::WHEEL) == 0 {
                    req.flags |= vhid_mouse_flags::WHEEL;
                    req.wheel = amount;
                } else {
                    let Some(nw) = req.wheel.checked_add(amount) else {
                        break;
                    };
                    req.wheel = nw;
                }
                stage = 3;
            }
            Op::Scroll(amount, true) => {
                if (req.flags & vhid_mouse_flags::PAN) == 0 {
                    req.flags |= vhid_mouse_flags::PAN;
                    req.pan = amount;
                } else {
                    let Some(np) = req.pan.checked_add(amount) else {
                        break;
                    };
                    req.pan = np;
                }
                stage = 4;
            }
        }
        used += 1;
    }
    Some((req, used))
}

fn should_skip_touchpad_open_retry(
    failed_at: Option<Instant>,
    lost_at: &mut Option<Instant>,
    now: Instant,
) -> bool {
    let cooldown = match *lost_at {
        Some(lost) if now.saturating_duration_since(lost) < TOUCHPAD_RECOVERY_GRACE => {
            TOUCHPAD_RECOVERY_RETRY
        }
        _ => {
            *lost_at = None;
            RETRY
        }
    };
    failed_at.is_some_and(|at| now.saturating_duration_since(at) < cooldown)
}

fn norm_f32_to_u16(v: f32) -> u16 {
    if !v.is_finite() {
        return 0;
    }
    (v.clamp(0.0, 1.0) * 65535.0).round() as u16
}

impl VhfTouchpadSlot {
    pub fn acquire(&self) {
        self.inner.lock().unwrap().users += 1;
    }

    pub fn release(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.users = inner.users.saturating_sub(1);
        if inner.users > 0 {
            return;
        }
        self.ready.store(false, Ordering::Release);
        if let Some(handle) = inner.handle.take() {
            let rel = VhidTouchpadSubmitRequest::release_all(0).to_bytes();
            let _ = ioctl(handle.0, IOCTL_VHID_SUBMIT_TOUCHPAD, &rel, 0);
            let close = VhidSimpleRequest::new().to_bytes();
            let _ = ioctl(handle.0, IOCTL_VHID_CLOSE_TOUCHPAD, &close, 0);
            drop(handle);
            tracing::info!("first-party VHF Precision Touchpad closed");
        }
        inner.epoch = None;
        inner.failed_at = None;
        inner.lost_at = None;
        inner.confirmed_active = false;
    }

    /// Opens the VHF Precision Touchpad lazily on first packet with the device's physical dimensions.
    pub fn open(&self, width_mm: u16, height_mm: u16) -> Availability {
        if cfg!(test) {
            return Availability::NoDriver;
        }
        let mut inner = self.inner.lock().unwrap();
        if inner.handle.is_some() {
            return Availability::Ready;
        }
        let now = Instant::now();
        if should_skip_touchpad_open_retry(inner.failed_at, &mut inner.lost_at, now) {
            return Availability::NoDriver;
        }
        match open_verified_handle(feature_mask::VIRTUAL_TOUCHPAD) {
            Ok(handle) => {
                let req = VhidOpenTouchpadRequest::new(width_mm, height_mm).to_bytes();
                if let Err(err) = ioctl(handle.0, IOCTL_VHID_OPEN_TOUCHPAD, &req, 0) {
                    let msg = format!("VHF Precision Touchpad open failed: {err}");
                    tracing::warn!("{msg}");
                    inner.failed_at = Some(now);
                    self.ready.store(false, Ordering::Release);
                    return Availability::Failed(msg);
                }
                tracing::info!(
                    width_mm,
                    height_mm,
                    "first-party VHF Precision Touchpad ready"
                );
                inner.handle = Some(handle);
                inner.epoch = Some(now);
                inner.failed_at = None;
                inner.lost_at = None;
                inner.confirmed_active = false;
                self.ready.store(true, Ordering::Release);
                Availability::Ready
            }
            Err(avail) => {
                inner.failed_at = Some(now);
                self.ready.store(false, Ordering::Release);
                avail
            }
        }
    }

    /// Submits touchpad contacts and returns `Some((active, early_contacts))`, or `None` if not open.
    pub fn apply(&self, contacts: &[Contact], buttons: u8, now: Instant) -> Option<(bool, u64)> {
        if !self.ready.load(Ordering::Acquire) {
            return None;
        }
        let mut inner = self.inner.lock().unwrap();
        let raw_handle = inner.handle.as_ref()?.0;
        let epoch = *inner.epoch.get_or_insert(now);
        let scan_time = ((now.saturating_duration_since(epoch).as_micros() / 100) % 65536) as u16;
        let mut req = VhidTouchpadSubmitRequest {
            header: rubylight_vgamepad_proto::protocol::RequestHeader::new(
                VhidTouchpadSubmitRequest::WIRE_SIZE as u32,
            ),
            buttons,
            contact_count: contacts.len().min(MAX_CONTACTS) as u8,
            flags: 0,
            scan_time,
            reserved: 0,
            contacts: [VhidTouchpadContact::default(); MAX_CONTACTS],
        };
        for (dst, src) in req
            .contacts
            .iter_mut()
            .zip(contacts.iter().take(MAX_CONTACTS))
        {
            *dst = VhidTouchpadContact {
                id: src.id,
                event: src.event,
                reserved: [0; 3],
                x: norm_f32_to_u16(src.x),
                y: norm_f32_to_u16(src.y),
            };
        }
        let submit_bytes = req.to_bytes();
        if let Err(err) = ioctl(raw_handle, IOCTL_VHID_SUBMIT_TOUCHPAD, &submit_bytes, 0) {
            let lost = is_handle_lost(&err);
            if lost {
                invalidate_probe_cache();
            }
            tracing::warn!(%err, lost, "VHF Precision Touchpad submit failed");
            inner.handle = None;
            inner.confirmed_active = false;
            // On sleep/resume (`ERROR_DEVICE_REMOVED` / lost handle), allow bounded short-interval
            // retries so `touchpad_packet()` recreates VHF instead of permanently falling back to usbip-win2.
            if lost {
                inner.failed_at = None;
                inner.lost_at.get_or_insert(now);
            } else {
                inner.failed_at = Some(now);
                inner.lost_at = None;
            }
            self.ready.store(false, Ordering::Release);
            return None;
        }
        if inner.confirmed_active {
            return Some((true, 0));
        }
        let q = VhidSimpleRequest::new().to_bytes();
        let status = ioctl(
            raw_handle,
            IOCTL_VHID_QUERY_TOUCHPAD,
            &q,
            VhidTouchpadStatusResponse::WIRE_SIZE,
        )
        .ok()
        .and_then(|bytes| VhidTouchpadStatusResponse::from_bytes(&bytes));
        match status {
            Some(s) => {
                if s.active != 0 {
                    inner.confirmed_active = true;
                }
                Some((s.active != 0, u64::from(s.early_contacts)))
            }
            None => Some((true, 0)),
        }
    }

    pub fn release_all(&self, now: Instant) {
        if !self.ready.load(Ordering::Acquire) {
            return;
        }
        let inner = self.inner.lock().unwrap();
        let Some(handle) = inner.handle.as_ref() else {
            return;
        };
        let scan_time = inner.epoch.map_or(0, |e| {
            ((now.saturating_duration_since(e).as_micros() / 100) % 65536) as u16
        });
        let bytes = VhidTouchpadSubmitRequest::release_all(scan_time).to_bytes();
        let _ = ioctl(handle.0, IOCTL_VHID_SUBMIT_TOUCHPAD, &bytes, 0);
    }

    fn drop_dead_handle(&self) -> bool {
        let mut inner = self.inner.lock().unwrap();
        self.ready.store(false, Ordering::Release);
        inner.confirmed_active = false;
        inner.failed_at = None;
        inner.lost_at = Some(Instant::now());
        inner.handle.take().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vhf_mouse_and_touchpad_descriptors_match_usbip_byte_for_byte() {
        assert_eq!(
            rubylight_vgamepad_proto::profiles::vhid_input::MOUSE_REPORT_DESCRIPTOR,
            butterpollo_input_policy::virtual_hid::MOUSE_REPORT_DESCRIPTOR,
            "VHF mouse descriptor must match USB/IP mouse descriptor byte-for-byte"
        );
        for (w, h) in [(0, 0), (105, 70), (130, 85), (4000, 4000)] {
            assert_eq!(
                rubylight_vgamepad_proto::profiles::vhid_input::ptp_report_descriptor(w, h)
                    .as_slice(),
                butterpollo_input_policy::virtual_hid::touchpad_report_descriptor(w, h).as_slice(),
                "VHF Precision Touchpad descriptor ({w}x{h}) must match USB/IP descriptor byte-for-byte"
            );
        }
        assert_eq!(
            rubylight_vgamepad_proto::profiles::vhid_input::PTP_CERTIFICATION_BLOB,
            butterpollo_input_policy::virtual_hid::PTP_CERTIFICATION_BLOB
        );
    }

    #[test]
    fn norm_f32_scaling_clamps_non_finite_and_bounds() {
        assert_eq!(norm_f32_to_u16(0.0), 0);
        assert_eq!(norm_f32_to_u16(1.0), 65535);
        assert_eq!(norm_f32_to_u16(-5.0), 0);
        assert_eq!(norm_f32_to_u16(2.5), 65535);
        assert_eq!(norm_f32_to_u16(f32::NAN), 0);
        assert_eq!(norm_f32_to_u16(f32::INFINITY), 0);
    }

    #[test]
    fn handle_lost_detects_e_handle_and_error_device_removed() {
        let e_handle = windows::core::Error::from_hresult(E_HANDLE);
        let removed = windows::core::Error::from_hresult(ERROR_DEVICE_REMOVED.to_hresult());
        let terminated =
            windows::core::Error::from_hresult(ERROR_DRIVER_PROCESS_TERMINATED.to_hresult());
        let other = windows::core::Error::from_hresult(windows::Win32::Foundation::E_FAIL);
        assert!(is_handle_lost(&e_handle));
        assert!(is_handle_lost(&removed));
        assert!(is_handle_lost(&terminated));
        assert!(!is_handle_lost(&other));
    }

    #[test]
    fn drop_dead_handles_resets_ready_flags_and_probe_cache() {
        let now = Instant::now();
        {
            let mut kb = VHF_KEYBOARD.inner.lock().unwrap();
            kb.failed_at = Some(now);
            VHF_KEYBOARD.ready.store(true, Ordering::Release);
        }
        {
            let mut mouse = VHF_MOUSE.inner.lock().unwrap();
            mouse.failed_at = Some(now);
            VHF_MOUSE.ready.store(true, Ordering::Release);
        }
        {
            let mut tp = VHF_TOUCHPAD.inner.lock().unwrap();
            tp.failed_at = Some(now);
            tp.confirmed_active = true;
            tp.lost_at = None;
            VHF_TOUCHPAD.ready.store(true, Ordering::Release);
        }

        {
            let mut cache = PROBE_CACHE.lock().unwrap();
            cache.checked_at = Some(now);
            cache.features = feature_mask::VIRTUAL_KEYBOARD | feature_mask::VIRTUAL_MOUSE;
            CACHED_FEATURES.store(cache.features, Ordering::Release);
        }

        drop_dead_handles();

        assert!(!VHF_KEYBOARD.ready.load(Ordering::Acquire));
        assert!(VHF_KEYBOARD.inner.lock().unwrap().failed_at.is_none());
        assert!(!VHF_MOUSE.ready.load(Ordering::Acquire));
        assert!(VHF_MOUSE.inner.lock().unwrap().failed_at.is_none());
        assert!(!VHF_TOUCHPAD.ready.load(Ordering::Acquire));
        {
            let tp = VHF_TOUCHPAD.inner.lock().unwrap();
            assert!(tp.failed_at.is_none());
            assert!(!tp.confirmed_active);
            assert!(tp.lost_at.is_some());
        }
        assert_eq!(CACHED_FEATURES.load(Ordering::Acquire), 0);
        {
            let cache = PROBE_CACHE.lock().unwrap();
            assert!(cache.checked_at.is_none());
            assert_eq!(cache.features, 0);
        }
    }

    #[test]
    fn next_mouse_request_coalesces_compatible_ops_without_reordering() {
        use butterpollo_input_policy::virtual_hid::button;

        // Button followed by multiple relative moves and vertical/horizontal scrolls
        // packs into a single IOCTL in driver evaluation order.
        let ops = [
            Op::Button(button::LEFT, true),
            Op::Motion(3, -2),
            Op::Motion(4, 5),
            Op::Scroll(-120, false),
            Op::Scroll(60, false),
            Op::Scroll(30, true),
        ];
        let (req, used) = next_mouse_request(&ops).unwrap();
        assert_eq!(used, ops.len());
        assert_eq!(
            req.flags,
            vhid_mouse_flags::BUTTON
                | vhid_mouse_flags::RELATIVE
                | vhid_mouse_flags::WHEEL
                | vhid_mouse_flags::PAN
        );
        assert_eq!(req.button_bit, button::LEFT);
        assert_eq!(req.button_down, 1);
        assert_eq!((req.x, req.y), (7, 3));
        assert_eq!((req.wheel, req.pan), (-60, 30));

        // Motion before Button MUST split so Button is not evaluated ahead of Motion.
        let split_ops = [Op::Motion(5, 1), Op::Button(button::RIGHT, true)];
        let (first, used1) = next_mouse_request(&split_ops).unwrap();
        assert_eq!(used1, 1);
        assert_eq!(first.flags, vhid_mouse_flags::RELATIVE);
        assert_eq!((first.x, first.y), (5, 1));
        let (second, used2) = next_mouse_request(&split_ops[used1..]).unwrap();
        assert_eq!(used2, 1);
        assert_eq!(second.flags, vhid_mouse_flags::BUTTON);
        assert_eq!((second.button_bit, second.button_down), (button::RIGHT, 1));

        // Absolute and Relative share (x, y), so they must split.
        let abs_rel = [Op::Absolute(100, 200), Op::Motion(2, -1)];
        let (abs_req, used_abs) = next_mouse_request(&abs_rel).unwrap();
        assert_eq!(used_abs, 1);
        assert_eq!(abs_req.flags, vhid_mouse_flags::ABSOLUTE);
        assert_eq!((abs_req.x, abs_req.y), (100, 200));

        // Pan before Wheel must split so horizontal pan isn't emitted after vertical wheel.
        let pan_wheel = [Op::Scroll(30, true), Op::Scroll(120, false)];
        let (pan_req, used_pan) = next_mouse_request(&pan_wheel).unwrap();
        assert_eq!(used_pan, 1);
        assert_eq!(pan_req.flags, vhid_mouse_flags::PAN);
        assert_eq!(pan_req.pan, 30);

        // Two buttons split, and delta limits / i16 scroll overflow split cleanly.
        let two_buttons = [
            Op::Button(button::LEFT, true),
            Op::Button(button::RIGHT, false),
        ];
        assert_eq!(next_mouse_request(&two_buttons).unwrap().1, 1);

        let big_motion = [Op::Motion(MAX_COALESCED_MOUSE_DELTA, 0), Op::Motion(1, 0)];
        assert_eq!(next_mouse_request(&big_motion).unwrap().1, 1);

        let min_first = [Op::Motion(i32::MIN, 0), Op::Motion(-1, 0)];
        let (min_req, used_min_first) = next_mouse_request(&min_first).unwrap();
        assert_eq!(used_min_first, 1);
        assert_eq!(min_req.x, i32::MIN);

        let min_second = [Op::Motion(-1, 0), Op::Motion(i32::MIN, 0)];
        assert_eq!(next_mouse_request(&min_second).unwrap().1, 1);

        let big_scroll = [Op::Scroll(i16::MAX, false), Op::Scroll(1, false)];
        assert_eq!(next_mouse_request(&big_scroll).unwrap().1, 1);
    }

    #[test]
    fn touchpad_open_cooldown_uses_short_retries_within_recovery_grace() {
        let base = Instant::now();
        let mut lost_at = Some(base);
        let failed_at = Some(base);

        // Immediately after a lost-handle reopen attempt, skip within 250 ms.
        assert!(should_skip_touchpad_open_retry(
            failed_at,
            &mut lost_at,
            base + Duration::from_millis(50)
        ));
        assert!(lost_at.is_some());

        // At 250 ms inside the 3 s grace window, allow another reopen attempt.
        assert!(!should_skip_touchpad_open_retry(
            failed_at,
            &mut lost_at,
            base + TOUCHPAD_RECOVERY_RETRY
        ));
        assert!(lost_at.is_some());

        // Once the 3 s grace window expires, clear `lost_at` and enforce full 5 s RETRY.
        assert!(should_skip_touchpad_open_retry(
            Some(base + Duration::from_millis(2900)),
            &mut lost_at,
            base + TOUCHPAD_RECOVERY_GRACE
        ));
        assert!(lost_at.is_none());
    }
}
