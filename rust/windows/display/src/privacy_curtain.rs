//! Win32 topmost `WDA_EXCLUDEFROMCAPTURE` privacy curtain windows for physical monitors.
//!
//! Creates non-activating, click-through topmost popup windows covering physical monitors
//! while a stream runs, excluded from WGC/Desktop Duplication capture via
//! `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)`.
//!
//! Fail-safe guarantees:
//! - Registers local emergency hotkey `Ctrl+Alt+Esc` directly on the curtain thread to
//!   immediately destroy all curtain windows.
//! - Monitors the active Windows input desktop and reports lost coverage if Windows switches
//!   to a secure desktop (UAC / Lock screen / Ctrl+Alt+Del).
//! - Dropping [`CurtainHandle`] signals the worker's shutdown event and joins the worker
//!   thread, destroying every window on stream end or unwind.
//! - Because the HWNDs belong to this process, a host crash causes Windows to destroy
//!   them immediately so the local user can never be locked behind a black window.

use anyhow::{Context, Result};
use butterpollo_session::privacy_curtain::{
    Coverage, DismissKey, MonitorRect, PrivacyCurtainMode, select_target_monitors,
    supports_exclude_from_capture,
};
use std::{
    ffi::c_void,
    mem::size_of,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{
            COLORREF, CloseHandle, HANDLE, HWND, LPARAM, LRESULT, RECT, WAIT_OBJECT_0, WPARAM,
        },
        Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, CreateSolidBrush, DIB_RGB_COLORS,
            DT_CENTER, DT_WORDBREAK, DeleteObject, DrawTextW, EndPaint, FillRect, HALFTONE, HBRUSH,
            InvalidateRect, PAINTSTRUCT, SRCCOPY, SetBkMode, SetStretchBltMode, SetTextColor,
            StretchDIBits, TRANSPARENT, UpdateWindow,
        },
        System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject},
        UI::{
            Input::KeyboardAndMouse::{
                HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_ESCAPE,
            },
            WindowsAndMessaging::{
                CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
                DispatchMessageW, EnumWindows, GWLP_USERDATA, GetClassNameW, GetClientRect,
                GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, HTTRANSPARENT,
                HWND_TOPMOST, IsIconic, IsWindowVisible, KillTimer, LWA_ALPHA, MSG,
                MsgWaitForMultipleObjects, PM_NOREMOVE, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
                RegisterClassW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
                SetLayeredWindowAttributes, SetTimer, SetWindowDisplayAffinity, SetWindowLongPtrW,
                SetWindowPos, ShowWindow, WDA_EXCLUDEFROMCAPTURE, WM_DISPLAYCHANGE, WM_ERASEBKGND,
                WM_HOTKEY, WM_NCDESTROY, WM_NCHITTEST, WM_PAINT, WM_QUIT, WM_TIMER, WNDCLASSW,
                WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
    core::w,
};

const EMERGENCY_HOTKEY_ID: i32 = 0x524C;
const DESKTOP_CHECK_INTERVAL_MS: u32 = 500;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(2);

/// Manual-reset event shared by the window worker and its owner.
struct ShutdownEvent(HANDLE);

impl ShutdownEvent {
    fn new() -> Result<Self> {
        // SAFETY: an unnamed manual-reset event, initially unset; this value
        // owns the handle until the last `Arc` clone drops.
        Ok(Self(unsafe {
            CreateEventW(None, true, false, windows::core::PCWSTR::null())?
        }))
    }

    fn set(&self) {
        // SAFETY: `self.0` is owned by this value and stays open while any
        // `Arc<ShutdownEvent>` clone is alive.
        let _ = unsafe { SetEvent(self.0) };
    }
}
impl Drop for ShutdownEvent {
    fn drop(&mut self) {
        // SAFETY: `self.0` is owned by this value and closed exactly once, here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}
// SAFETY: `SetEvent`/`CloseHandle` are thread-safe kernel calls on the owned
// handle, and none needs `&mut self`.
unsafe impl Send for ShutdownEvent {}
// SAFETY: `SetEvent`/`CloseHandle` are thread-safe kernel calls on the owned
// handle, and none needs `&mut self`.
unsafe impl Sync for ShutdownEvent {}

/// Decoded top-down 32bpp BGRA poster image ready for GDI `StretchDIBits`.
#[derive(Clone)]
pub struct PosterBitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl PosterBitmap {
    /// Whether `width`, `height`, and `bgra` satisfy GDI `StretchDIBits` bounds
    /// (`1..=i32::MAX` dimensions and at least `width * height * 4` BGRA bytes).
    fn is_valid_dib(&self) -> bool {
        let Ok(w) = i32::try_from(self.width) else {
            return false;
        };
        let Ok(h) = i32::try_from(self.height) else {
            return false;
        };
        if w <= 0 || h <= 0 {
            return false;
        }
        usize::try_from(self.width)
            .ok()
            .and_then(|uw| uw.checked_mul(usize::try_from(self.height).ok()?))
            .and_then(|pixels| pixels.checked_mul(4))
            .is_some_and(|needed| self.bgra.len() >= needed)
    }
}

/// Specification for raising physical monitor privacy curtains.
pub struct CurtainSpec {
    pub mode: PrivacyCurtainMode,
    pub captured_output: Option<String>,
    pub poster: Option<PosterBitmap>,
}

/// Shared thread-local paint state read by every curtain window on the curtain thread.
struct PaintState {
    hint: String,
    mode: PrivacyCurtainMode,
    poster: Option<PosterBitmap>,
}

/// RAII handle to active Win32 privacy curtain windows. Dropping signals the
/// worker's shutdown event and joins the curtain thread, destroying every
/// window before returning.
pub struct CurtainHandle {
    shutdown: Option<Arc<ShutdownEvent>>,
    coverage: Arc<Mutex<Observation>>,
    worker: Option<thread::JoinHandle<()>>,
}

#[derive(Default)]
struct Observation {
    outputs: Option<Option<String>>,
    paint: Option<(PrivacyCurtainMode, Option<PosterBitmap>)>,
    shortcut: Option<DismissKey>,
    registered: Arc<AtomicBool>,
    sample: Coverage,
    // Preserve a gap even when SetWindowPos or a replacement immediately fixes it.
    lost: bool,
}

/// Pure check for whether `name` is the regular interactive `"Default"` desktop
/// (rejecting `Winlogon` / secure desktops, screensavers, or unreadable desktops).
pub(crate) fn is_default_desktop(name: Option<&str>) -> bool {
    name.is_some_and(|n| n.eq_ignore_ascii_case("Default"))
}

/// Pure check for whether Windows switched away from the initial input desktop (including
/// switching to a secure UAC / Lock screen desktop where `OpenInputDesktop` returns `None`).
pub(crate) fn desktop_is_switched(start: Option<&str>, current: Option<&str>) -> bool {
    match (start, current) {
        (Some(_), None) => true,
        (Some(a), Some(b)) => !a.eq_ignore_ascii_case(b),
        _ => false,
    }
}

impl CurtainHandle {
    /// The HWND owner applies updates between message batches. Never close a
    /// popup just because a peer started capturing another output.
    pub fn set_outputs(&self, outputs: Option<String>) {
        self.coverage.lock().unwrap().outputs = Some(outputs);
    }

    pub fn repaint(&self, mode: PrivacyCurtainMode, image: Option<PosterBitmap>) {
        self.coverage.lock().unwrap().paint = Some((mode, image));
    }

    pub fn coverage(&self) -> Coverage {
        let mut sample = self.coverage.lock().unwrap().sample;
        if self.needs_retry() {
            sample.covered = 0;
        }
        sample
    }

    pub fn signal_stop(&self) {
        if let Some(shutdown) = &self.shutdown {
            shutdown.set();
        }
    }

    pub fn take_loss(&self) -> bool {
        std::mem::take(&mut self.coverage.lock().unwrap().lost)
    }

    pub fn needs_retry(&self) -> bool {
        self.worker
            .as_ref()
            .is_none_or(thread::JoinHandle::is_finished)
    }

    /// Raise privacy curtains over all eligible physical monitors.
    ///
    /// `on_emergency_dismiss` is invoked if the local user presses `Ctrl+Alt+Esc`.
    pub fn show(
        spec: CurtainSpec,
        on_emergency_dismiss: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        Self::show_until(spec, on_emergency_dismiss, || false)
    }

    pub fn show_until(
        spec: CurtainSpec,
        on_emergency_dismiss: impl Fn() + Send + 'static,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self> {
        Self::show_with_shortcut(
            spec,
            on_emergency_dismiss,
            cancelled,
            false,
            (
                "Dismiss curtain".into(),
                "End the stream to dismiss the curtain.".into(),
            ),
        )
    }

    pub fn shortcut(&self) -> (Option<DismissKey>, Arc<AtomicBool>) {
        let state = self.coverage.lock().unwrap();
        (state.shortcut, state.registered.clone())
    }

    pub fn show_with_shortcut(
        spec: CurtainSpec,
        on_emergency_dismiss: impl Fn() + Send + 'static,
        cancelled: impl Fn() -> bool,
        shared: bool,
        hints: (String, String),
    ) -> Result<Self> {
        if spec.mode == PrivacyCurtainMode::Off {
            anyhow::bail!("cannot show privacy curtain when mode is off");
        }
        let deadline = std::time::Instant::now() + STARTUP_TIMEOUT;
        let shutdown = Arc::new(ShutdownEvent::new()?);
        let worker_shutdown = Arc::clone(&shutdown);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("privacy-curtain".into())
            .spawn(move || {
                let Ok(monitors) = read_layout(STARTUP_TIMEOUT) else {
                    return;
                };
                // SAFETY: this worker retains the event until it exits.
                if unsafe { WaitForSingleObject(worker_shutdown.0, 0) } == WAIT_OBJECT_0 {
                    return;
                }
                run_curtain_thread(
                    monitors,
                    spec,
                    shared,
                    hints,
                    worker_shutdown,
                    ready_tx,
                    on_emergency_dismiss,
                );
            })
            .context("starting privacy curtain thread")?;

        while !cancelled() && std::time::Instant::now() < deadline {
            match ready_rx.recv_timeout(Duration::from_millis(25)) {
                Ok(coverage) => {
                    return Ok(Self {
                        shutdown: Some(shutdown),
                        coverage,
                        worker: Some(worker),
                    });
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        // Latches even before the first popup. The worker owns its windows
        // and event until cleanup, and a late ready send never blocks.
        shutdown.set();
        anyhow::bail!("privacy curtain startup cancelled, failed or timed out")
    }
}

impl Drop for CurtainHandle {
    fn drop(&mut self) {
        // Signal by event, never by thread id: the manual-reset event stays
        // valid (and harmless) even if the worker already exited, and wakes
        // its message loop immediately if it has not.
        self.signal_stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Enumerate active Windows monitors with desktop coordinates and virtual-display flags.
pub fn current_monitor_rects() -> Result<Vec<MonitorRect>> {
    crate::desktop::on_input_desktop(monitor_rects)
}

type LayoutReply = mpsc::SyncSender<Result<Vec<MonitorRect>>>;

/// One outstanding driver call for the whole process. The HWND owner must
/// always get back to its shutdown event, even when QueryDisplayConfig hangs.
fn read_layout(timeout: Duration) -> Result<Vec<MonitorRect>> {
    static READER: std::sync::OnceLock<mpsc::SyncSender<LayoutReply>> = std::sync::OnceLock::new();
    let reader = READER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel::<LayoutReply>(1);
        let _ = thread::Builder::new()
            .name("curtain-layout".into())
            .spawn(move || {
                for reply in rx {
                    let _ = reply.send(current_monitor_rects());
                }
            });
        tx
    });
    query_layout(reader, timeout)
}

fn query_layout(
    reader: &mpsc::SyncSender<LayoutReply>,
    timeout: Duration,
) -> Result<Vec<MonitorRect>> {
    let (tx, rx) = mpsc::sync_channel(1);
    reader
        .try_send(tx)
        .map_err(|_| anyhow::anyhow!("monitor query busy"))?;
    rx.recv_timeout(timeout)
        .context("monitor query timed out")?
}

#[test]
fn stalled_driver_cannot_block_the_popup_owner_or_queue_unbounded_queries() {
    let (reader, stalled) = mpsc::sync_channel(1);
    assert!(query_layout(&reader, Duration::ZERO).is_err());
    assert!(query_layout(&reader, Duration::ZERO).is_err());
    assert!(stalled.try_recv().unwrap().send(Ok(vec![])).is_err());
    assert!(stalled.try_recv().is_err());
}

fn monitor_rects() -> Result<Vec<MonitorRect>> {
    let monitors = crate::display::basic_monitors()?;
    Ok(monitors
        .into_iter()
        .map(|monitor| {
            let Some(mode) = crate::display::mode(&monitor.display_name)
                .ok()
                .filter(|mode| mode.dmPelsWidth > 0 && mode.dmPelsHeight > 0)
            else {
                // Count the output but never verify an unreadable rectangle.
                return MonitorRect {
                    is_virtual: monitor.is_rubylight(),
                    device_id: monitor.device_id,
                    display_name: monitor.display_name,
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                };
            };
            // SAFETY: `mode` is a display DEVMODEW whose union holds `dmPosition`.
            let position = unsafe { mode.Anonymous1.Anonymous2.dmPosition };
            let is_virtual = monitor.is_rubylight();
            MonitorRect {
                device_id: monitor.device_id,
                display_name: monitor.display_name,
                x: position.x,
                y: position.y,
                width: mode.dmPelsWidth,
                height: mode.dmPelsHeight,
                is_virtual,
            }
        })
        .collect())
}

thread_local! {
    static PAINTED: std::cell::RefCell<std::collections::HashSet<isize>> = Default::default();
    // Windows sends the change to every popup. Read the layout once outside the callback.
    static DISPLAY_CHANGED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn cloaked(hwnd: HWND) -> Option<bool> {
    let mut value = 0u32;
    // SAFETY: DWM writes the four-byte cloak value or rejects a stale HWND.
    unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut value as *mut u32).cast(), 4) }
        .ok()
        .map(|()| value != 0)
}

/// Ordinary app windows count at any size. Limit the shell exception to
/// compact overlays: CoreWindow can also be a full application.
fn obstruction(screen: RECT, other: RECT, class: &str) -> bool {
    let w = screen
        .right
        .min(other.right)
        .saturating_sub(screen.left.max(other.left));
    let h = screen
        .bottom
        .min(other.bottom)
        .saturating_sub(screen.top.max(other.top));
    if w <= 0 || h <= 0 {
        return false;
    }
    let area = i64::from(screen.right - screen.left) * i64::from(screen.bottom - screen.top);
    !(matches!(
        class,
        "tooltips_class32" | "ToastWnd" | "Windows.UI.Core.CoreWindow" | "Xaml_WindowedPopupClass"
    ) && i64::from(w) * i64::from(h) <= area / 5)
}

fn unobscured(curtain: HWND, screen: RECT) -> bool {
    struct Scan {
        curtain: HWND,
        screen: RECT,
        reached: bool,
    }
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> windows::core::BOOL {
        // SAFETY: EnumWindows calls synchronously with our stack-owned Scan.
        // Each read may fail if the other program has just closed its window.
        unsafe {
            let scan = &mut *(data.0 as *mut Scan);
            if hwnd == scan.curtain {
                scan.reached = true;
                return false.into();
            }
            if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
                return true.into();
            }
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == std::process::id() || cloaked(hwnd) == Some(true) {
                return true.into();
            }
            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return false.into();
            }
            let mut name = [0; 64];
            let length = GetClassNameW(hwnd, &mut name).max(0) as usize;
            (!obstruction(
                scan.screen,
                rect,
                &String::from_utf16_lossy(&name[..length]),
            ))
            .into()
        }
    }
    let mut scan = Scan {
        curtain,
        screen,
        reached: false,
    };
    // SAFETY: the callback borrows scan only during this z-order walk.
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM((&mut scan as *mut Scan) as isize));
    }
    scan.reached
}

fn arrange<T>(
    windows: &mut Vec<(T, MonitorRect)>,
    targets: Vec<MonitorRect>,
    mut create: impl FnMut(&MonitorRect) -> Option<T>,
    mut close: impl FnMut(T),
) {
    let mut previous = std::mem::take(windows);
    for monitor in targets {
        let existing = previous.iter().position(|(_, old)| {
            old.device_id == monitor.device_id && old.display_name == monitor.display_name
        });
        if let Some(window) = existing
            .map(|i| previous.swap_remove(i).0)
            .or_else(|| create(&monitor))
        {
            windows.push((window, monitor));
        }
    }
    for (window, _) in previous {
        close(window);
    }
}

fn run_curtain_thread(
    monitors: Vec<MonitorRect>,
    spec: CurtainSpec,
    shared: bool,
    hints: (String, String),
    shutdown: Arc<ShutdownEvent>,
    ready_tx: mpsc::SyncSender<Arc<Mutex<Observation>>>,
    on_emergency_dismiss: impl Fn(),
) {
    // Atomically verify the active input desktop is `"Default"` and attach this
    // dedicated thread to that exact handle, refusing secure desktops (`Winlogon`
    // / UAC / Lock screen) and any `SetThreadDesktop` failure without a TOCTOU gap.
    let Some(desktop_at_start) = crate::desktop::attach_default_desktop() else {
        tracing::info!(
            "non-default, secure, or unattachable input desktop active; refusing to raise privacy curtain"
        );
        let _ = ready_tx.send(Arc::new(Mutex::new(Observation {
            lost: false,
            sample: Coverage {
                total: Coverage::physical(&monitors),
                covered: 0,
            },
            ..Default::default()
        })));
        return;
    };

    // SAFETY: All Win32 window, hotkey, and timer operations below execute exclusively on
    // this dedicated thread and are cleaned up before the thread returns.
    unsafe {
        let mut msg = MSG::default();
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);

        let class_name = w!("RubylightPrivacyCurtain");
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(curtain_wnd_proc),
            lpszClassName: class_name,
            ..Default::default()
        };
        // RegisterClassW returns 0 if already registered (ERROR_CLASS_ALREADY_EXISTS), which is fine.
        let _ = RegisterClassW(&wc);

        let shortcut = DismissKey::choose(shared, |key| {
            RegisterHotKey(
                None,
                EMERGENCY_HOTKEY_ID,
                HOT_KEY_MODIFIERS(key.modifiers()) | MOD_NOREPEAT,
                u32::from(VK_ESCAPE.0),
            )
            .is_ok()
        });
        let hotkey_ok = !shared && shortcut.is_some();
        let registered = Arc::new(AtomicBool::new(hotkey_ok));
        let hint = DismissKey::hint(shortcut, hints);
        let captured_output = std::cell::RefCell::new(spec.captured_output);
        let paint_state = Box::new(std::cell::RefCell::new(PaintState {
            mode: spec.mode,
            poster: spec.poster,
            hint,
        }));

        // `WS_EX_LAYERED` + `WS_EX_TRANSPARENT` makes the topmost popup truly click-through
        // across processes so mouse clicks always reach the real desktop/game underneath.
        let ex_style =
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let state_ptr = std::ptr::from_ref(&*paint_state) as isize;
        let exclude = supports_exclude_from_capture(crate::display::windows_build());
        let targets =
            select_target_monitors(&monitors, captured_output.borrow().as_deref(), exclude);
        let mut windows: Vec<(HWND, MonitorRect)> = Vec::with_capacity(targets.len());

        let create = |monitor: &MonitorRect| {
            if WaitForSingleObject(shutdown.0, 0) == WAIT_OBJECT_0 {
                return None;
            }
            let Ok(hwnd) = CreateWindowExW(
                ex_style,
                class_name,
                w!("Rubylight Privacy Curtain"),
                WS_POPUP,
                monitor.x,
                monitor.y,
                monitor.width as i32,
                monitor.height as i32,
                None,
                None,
                None,
                None,
            ) else {
                tracing::warn!(
                    display = %monitor.display_name,
                    "failed to create privacy curtain window"
                );
                return None;
            };
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr);
            if SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA).is_err() {
                let _ = DestroyWindow(hwnd);
                return None;
            }

            // Exclude from WGC / Desktop Duplication BEFORE showing the window.
            if let Err(error) = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE) {
                let definitely_uncaptured = captured_output
                    .borrow()
                    .as_deref()
                    .is_some_and(|out| !out.trim().is_empty() && !monitor.matches_output(out));
                if !definitely_uncaptured {
                    tracing::warn!(
                        %error,
                        display = %monitor.display_name,
                        "SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) failed on captured or unknown display; skipping curtain to avoid blacking out the stream"
                    );
                    let _ = DestroyWindow(hwnd);
                    return None;
                }
                tracing::debug!(
                    %error,
                    display = %monitor.display_name,
                    "WDA_EXCLUDEFROMCAPTURE unavailable on uncaptured physical monitor; keeping curtain"
                );
            }

            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                monitor.x,
                monitor.y,
                monitor.width as i32,
                monitor.height as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            Some(hwnd)
        };
        let close = |hwnd| {
            let _ = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(hwnd);
        };
        arrange(&mut windows, targets, create, close);

        // A stale HWND may already name another window. Only touch our own popups.
        let ours = |hwnd| GetWindowLongPtrW(hwnd, GWLP_USERDATA) == state_ptr;
        let verified = |windows: &[(HWND, MonitorRect)]| {
            windows
                .iter()
                .filter(|(hwnd, m)| {
                    let mut r = RECT::default();
                    if !ours(*hwnd) {
                        return false;
                    }
                    let _ = UpdateWindow(*hwnd);
                    IsWindowVisible(*hwnd).as_bool()
                        && PAINTED.with_borrow(|seen| seen.contains(&(hwnd.0 as isize)))
                        && cloaked(*hwnd) == Some(false)
                        && GetWindowRect(*hwnd, &mut r).is_ok()
                        && (r.left, r.top, r.right - r.left, r.bottom - r.top)
                            == (m.x, m.y, m.width as i32, m.height as i32)
                        && unobscured(*hwnd, r)
                })
                .count() as u32
        };
        let count = Arc::new(Mutex::new(Observation {
            outputs: None,
            paint: None,
            shortcut,
            registered: registered.clone(),
            lost: false,
            sample: Coverage {
                covered: verified(&windows),
                total: Coverage::physical(&monitors),
            },
        }));
        let timer_id = SetTimer(None, 0, DESKTOP_CHECK_INTERVAL_MS, None);
        let _ = ready_tx.send(count.clone());

        // Drain queued messages (including initial WM_PAINT from ShowWindow)
        // before blocking in MsgWaitForMultipleObjects, and check the manual-reset
        // shutdown event first so a signal latched before the loop starts exits
        // immediately without stranding unread messages behind the wait.
        'message_loop: loop {
            if timer_id == 0 || WaitForSingleObject(shutdown.0, 0) == WAIT_OBJECT_0 {
                break;
            }
            let mut check = false;
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).0 != 0 {
                if msg.message == WM_QUIT {
                    break 'message_loop;
                }
                if hotkey_ok
                    && msg.message == WM_HOTKEY
                    && msg.wParam.0 == EMERGENCY_HOTKEY_ID as usize
                {
                    on_emergency_dismiss();
                    break 'message_loop;
                }
                if msg.message == WM_TIMER && timer_id != 0 && msg.wParam.0 == timer_id {
                    check = true;
                    continue;
                }
                let _ = DispatchMessageW(&msg);
            }
            let changed = DISPLAY_CHANGED.replace(false);
            if changed || check {
                // A monitor can move or grow without a new stream. The timer also
                // catches missed broadcasts and retries while Windows changes modes.
                let current = crate::desktop::input_desktop_name();
                if desktop_is_switched(Some(&desktop_at_start), current.as_deref()) {
                    // Leave the popups on Default. Never draw on the secure desktop.
                    count.lock().unwrap().sample.covered = 0;
                    continue;
                }
                windows.retain(|(hwnd, _)| ours(*hwnd));
                let (outputs, paint) = {
                    let mut state = count.lock().unwrap();
                    (state.outputs.take(), state.paint.take())
                };
                if let Some(outputs) = outputs {
                    captured_output.replace(outputs);
                    // A previously uncaptured panel may now be captured. A
                    // popup whose exclusion failed must not black out a peer.
                    windows.retain(|(hwnd, monitor)| {
                        if exclude
                            && captured_output
                                .borrow()
                                .as_deref()
                                .is_none_or(|out| monitor.matches_output(out))
                            && SetWindowDisplayAffinity(*hwnd, WDA_EXCLUDEFROMCAPTURE).is_err()
                        {
                            close(*hwnd);
                            return false;
                        }
                        true
                    });
                }
                if let Some((mode, image)) = paint {
                    {
                        let mut state = paint_state.borrow_mut();
                        state.mode = mode;
                        state.poster = image;
                    }
                    for (hwnd, _) in &windows {
                        let _ = InvalidateRect(Some(*hwnd), None, false);
                        let _ = UpdateWindow(*hwnd);
                    }
                }
                let Ok(monitors) = read_layout(Duration::from_millis(100)) else {
                    count.lock().unwrap().sample.covered = 0;
                    continue;
                };
                let targets =
                    select_target_monitors(&monitors, captured_output.borrow().as_deref(), exclude);
                let total = Coverage::physical(&monitors);
                let before = verified(&windows);
                let lost = count.lock().unwrap().sample.complete()
                    && (before < windows.len() as u32
                        || before < total
                        || targets
                            .iter()
                            .any(|target| !windows.iter().any(|(_, old)| old == target)));
                arrange(&mut windows, targets, create, close);
                for (hwnd, monitor) in &windows {
                    let _ = SetWindowPos(
                        *hwnd,
                        Some(HWND_TOPMOST),
                        monitor.x,
                        monitor.y,
                        monitor.width as i32,
                        monitor.height as i32,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                let covered = verified(&windows);
                let mut observation = count.lock().unwrap();
                observation.lost |= lost;
                observation.sample = Coverage { total, covered };
                // New popups may already have paint messages waiting.
                continue;
            }
            let waited =
                MsgWaitForMultipleObjects(Some(&[shutdown.0]), false, INFINITE, QS_ALLINPUT);
            if waited.0 == WAIT_OBJECT_0.0 {
                break;
            }
            if waited.0 != WAIT_OBJECT_0.0 + 1 {
                // Any other result (e.g. WAIT_FAILED) must not spin the loop.
                break;
            }
        }

        if timer_id != 0 {
            let _ = KillTimer(None, timer_id);
        }
        count.lock().unwrap().sample.covered = 0;
        for (hwnd, _) in windows {
            if ours(hwnd) {
                close(hwnd);
            }
        }
        if hotkey_ok {
            let _ = UnregisterHotKey(None, EMERGENCY_HOTKEY_ID);
            registered.store(false, Ordering::Release);
        }
        drop(paint_state);
        // No thread-id clearing on exit: shutdown is signaled by the event,
        // whose late setting is harmless once this thread has finished.
    }
}

unsafe extern "system" fn curtain_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCDESTROY => {
            PAINTED.with_borrow_mut(|seen| seen.remove(&(hwnd.0 as isize)));
            // SAFETY: continue normal cleanup of this window.
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_DISPLAYCHANGE => {
            DISPLAY_CHANGED.set(true);
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            // SAFETY: `hwnd` is a live curtain window on the curtain thread, and `GWLP_USERDATA`
            // points to a live `PaintState` while any window exists (cleared before DestroyWindow).
            unsafe {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                let mut rect = RECT::default();
                let sized =
                    GetClientRect(hwnd, &mut rect).is_ok() && rect.right > 0 && rect.bottom > 0;
                let ptr =
                    GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const std::cell::RefCell<PaintState>;
                let borrowed = ptr.as_ref().map(|state| state.borrow());
                let state = borrowed.as_deref();
                let bg_color = match state.map(|s| s.mode) {
                    Some(PrivacyCurtainMode::Poster) => COLORREF(0x0014_0F0C),
                    _ => COLORREF(0x0000_0000),
                };
                let brush: HBRUSH = CreateSolidBrush(bg_color);
                let filled = sized && !hdc.is_invalid() && FillRect(hdc, &rect, brush) != 0;
                let _ = DeleteObject(brush.into());

                if let Some(state) = state
                    && state.mode == PrivacyCurtainMode::Poster
                {
                    let client_w = (rect.right - rect.left).max(1);
                    let client_h = (rect.bottom - rect.top).max(1);
                    if let Some(poster) = state.poster.as_ref().filter(|p| p.is_valid_dib()) {
                        let (dst_x, dst_y, dst_w, dst_h) = aspect_fit_rect(
                            client_w as u32,
                            client_h as u32,
                            poster.width,
                            poster.height,
                        );
                        let bmi = BITMAPINFO {
                            bmiHeader: BITMAPINFOHEADER {
                                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                                biWidth: poster.width as i32,
                                biHeight: -(poster.height as i32),
                                biPlanes: 1,
                                biBitCount: 32,
                                biCompression: BI_RGB.0,
                                ..Default::default()
                            },
                            ..Default::default()
                        };
                        let _ = SetStretchBltMode(hdc, HALFTONE);
                        let _ = StretchDIBits(
                            hdc,
                            dst_x,
                            dst_y,
                            dst_w as i32,
                            dst_h as i32,
                            0,
                            0,
                            poster.width as i32,
                            poster.height as i32,
                            Some(poster.bgra.as_ptr().cast::<c_void>()),
                            &bmi,
                            DIB_RGB_COLORS,
                            SRCCOPY,
                        );
                    } else {
                        let _ = SetBkMode(hdc, TRANSPARENT);
                        let _ = SetTextColor(hdc, COLORREF(0x00E6_E6E6));
                        let mut text: Vec<u16> = "Rubylight".encode_utf16().collect();
                        let mut text_rect = RECT {
                            left: rect.left + 40,
                            top: rect.top + (client_h / 2).saturating_sub(40),
                            right: rect.right - 40,
                            bottom: rect.bottom - 40,
                        };
                        let _ = DrawTextW(hdc, &mut text, &mut text_rect, DT_CENTER | DT_WORDBREAK);
                    }
                    // A solid strip keeps the actual exit instruction legible
                    // over any user-supplied image. Blank mode stays black.
                    let mut strip = RECT {
                        top: (client_h - 48).max(0),
                        ..rect
                    };
                    let band = CreateSolidBrush(COLORREF(0x0014_0F0C));
                    let _ = FillRect(hdc, &strip, band);
                    let _ = DeleteObject(band.into());
                    let _ = SetBkMode(hdc, TRANSPARENT);
                    let _ = SetTextColor(hdc, COLORREF(0x00FF_FFFF));
                    let mut hint = state.hint.encode_utf16().collect::<Vec<_>>();
                    strip.top += 14;
                    let _ = DrawTextW(hdc, &mut hint, &mut strip, DT_CENTER | DT_WORDBREAK);
                }
                let painted = EndPaint(hwnd, &ps).as_bool() && filled && state.is_some();
                PAINTED.with_borrow_mut(|seen| {
                    if painted {
                        seen.insert(hwnd.0 as isize);
                    } else {
                        seen.remove(&(hwnd.0 as isize));
                    }
                });
            }
            LRESULT(0)
        }
        // SAFETY: delegates unhandled messages to Windows' default window procedure.
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// Compute centered aspect-fit destination rectangle `(x, y, width, height)`.
pub(crate) fn aspect_fit_rect(
    box_w: u32,
    box_h: u32,
    img_w: u32,
    img_h: u32,
) -> (i32, i32, u32, u32) {
    if box_w == 0 || box_h == 0 || img_w == 0 || img_h == 0 {
        return (0, 0, box_w, box_h);
    }
    let scale_x = f64::from(box_w) / f64::from(img_w);
    let scale_y = f64::from(box_h) / f64::from(img_h);
    let scale = scale_x.min(scale_y);
    let dst_w = ((f64::from(img_w) * scale).round() as u32).clamp(1, box_w);
    let dst_h = ((f64::from(img_h) * scale).round() as u32).clamp(1, box_h);
    let dst_x = ((box_w - dst_w) / 2) as i32;
    let dst_y = ((box_h - dst_h) / 2) as i32;
    (dst_x, dst_y, dst_w, dst_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_fit_centers_landscape_and_portrait_images() {
        assert_eq!(aspect_fit_rect(1920, 1080, 1920, 1080), (0, 0, 1920, 1080));
        // Portrait 1000x2000 into 1920x1080 -> 540x1080 centered at x=690.
        assert_eq!(aspect_fit_rect(1920, 1080, 1000, 2000), (690, 0, 540, 1080));
        // Ultrawide 2000x500 into 1920x1080 -> 1920x480 centered at y=300.
        assert_eq!(aspect_fit_rect(1920, 1080, 2000, 500), (0, 300, 1920, 480));
    }

    #[test]
    fn curtains_follow_a_larger_moved_screen_and_replace_only_departed_monitors() {
        let screen = |name: &str| MonitorRect {
            device_id: name.into(),
            display_name: name.into(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            is_virtual: false,
        };
        let mut windows = vec![(1, screen("one")), (2, screen("two"))];
        let moved = MonitorRect {
            x: -3840,
            width: 3840,
            height: 2160,
            ..screen("two")
        };
        let mut closed = Vec::new();
        arrange(
            &mut windows,
            vec![moved.clone(), screen("three")],
            |_| Some(3),
            |id| closed.push(id),
        );
        assert_eq!(windows, [(2, moved), (3, screen("three"))]);
        assert_eq!(closed, [1]);
    }

    #[test]
    fn topmost_apps_obstruct_but_small_shell_surfaces_do_not() {
        let screen = RECT {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
        };
        let popup = RECT {
            left: -100,
            top: 20,
            right: 100,
            bottom: 120,
        };
        assert!(obstruction(screen, popup, "ExamplePlayer"));
        assert!(!obstruction(
            screen,
            RECT { left: 0, ..popup },
            "ExamplePlayer"
        ));
        for class in ["tooltips_class32", "Windows.UI.Core.CoreWindow", "ToastWnd"] {
            assert!(!obstruction(screen, popup, class));
            assert!(obstruction(screen, screen, class));
        }
    }

    #[test]
    fn shutdown_event_latches_when_set() {
        let shutdown = ShutdownEvent::new().unwrap();
        // SAFETY: `shutdown` owns the event until this test ends; zero timeout only reads it.
        assert_ne!(unsafe { WaitForSingleObject(shutdown.0, 0) }, WAIT_OBJECT_0);
        shutdown.set();
        // SAFETY: `shutdown` owns the event until this test ends; zero timeout only reads it.
        assert_eq!(unsafe { WaitForSingleObject(shutdown.0, 0) }, WAIT_OBJECT_0);
        // Manual-reset: a second waiter (e.g. a late Drop after the worker
        // exited) still sees the latched signal instead of blocking.
        // SAFETY: `shutdown` owns the event until this test ends; zero timeout only reads it.
        assert_eq!(unsafe { WaitForSingleObject(shutdown.0, 0) }, WAIT_OBJECT_0);
    }

    #[test]
    fn shutdown_never_posts_to_a_thread_id() {
        // Regression guard for the recycled-TID race: stopping the curtain
        // must go through the shutdown event the worker waits on, never a
        // message posted to a thread id that may have been reused.
        let src = include_str!("privacy_curtain.rs");
        assert!(src.contains("MsgWaitForMultipleObjects"));
        assert!(!src.contains(concat!("PostThread", "MessageW")));
        assert!(!src.contains(concat!("GetCurrent", "ThreadId")));
    }

    #[test]
    fn secure_desktop_access_denied_counts_as_desktop_switch() {
        assert!(is_default_desktop(Some("Default")));
        assert!(is_default_desktop(Some("default")));
        assert!(!is_default_desktop(Some("Winlogon")));
        assert!(!is_default_desktop(Some("Screen-saver")));
        assert!(!is_default_desktop(None));
        assert!(!desktop_is_switched(Some("Default"), Some("default")));
        assert!(desktop_is_switched(Some("Default"), Some("Winlogon")));
        assert!(desktop_is_switched(Some("Default"), None));
        assert!(!desktop_is_switched(None, None));
    }

    #[test]
    fn poster_bitmap_validation_guards_stretch_dibits_bounds() {
        let valid = PosterBitmap {
            width: 2,
            height: 3,
            bgra: vec![0u8; 2 * 3 * 4],
        };
        assert!(valid.is_valid_dib());

        let short = PosterBitmap {
            width: 2,
            height: 3,
            bgra: vec![0u8; 2 * 3 * 4 - 1],
        };
        assert!(!short.is_valid_dib());

        let zero = PosterBitmap {
            width: 0,
            height: 3,
            bgra: Vec::new(),
        };
        assert!(!zero.is_valid_dib());

        let overflow = PosterBitmap {
            width: u32::MAX,
            height: 2,
            bgra: vec![0u8; 16],
        };
        assert!(!overflow.is_valid_dib());
    }
}
