//! The PC's own mouse, told apart from what streams inject. Raw input from a device
//! names that device; input from `SendInput`, which the host injects for its clients, names none.
//! The host's own virtual devices (the virtual mouse, precision touchpad, and keyboard) do name
//! one, and are a stream's input too, not the PC's.
//! While a guest holds the mouse pointer (`butterpollo_session::multiclient::Kbm`), someone at
//! the PC takes pointer control back by using the local mouse; keyboards are shared concurrently.
use anyhow::{Context, Result};
use std::{
    collections::HashMap,
    sync::{Arc, Condvar, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::{
            ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
        },
        System::{LibraryLoader::GetModuleHandleW, Threading::GetCurrentThreadId},
        UI::{
            Input::{
                GetRawInputData, GetRawInputDeviceInfoW, HRAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
                RID_HEADER, RIDEV_DEVNOTIFY, RIDEV_INPUTSINK, RIDI_DEVICENAME,
                RegisterRawInputDevices,
            },
            WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GIDC_ARRIVAL,
                GIDC_REMOVAL, GetMessageW, HWND_MESSAGE, MSG, PostMessageW, PostThreadMessageW,
                RegisterClassW, SetTimer, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_INPUT,
                WM_INPUT_DEVICE_CHANGE, WM_QUIT, WM_TIMER, WNDCLASSW,
            },
        },
    },
    core::{PCWSTR, w},
};

/// Queued re-dispatch of `WM_INPUT_DEVICE_CHANGE` (which Windows sends directly
/// to the `WndProc` instead of posting to `GetMessageW`).
const WM_DEVICE_CHANGE_QUEUED: u32 = WM_APP + 1;
const LOCAL_INPUT_CLASS: PCWSTR = w!("RubylightLocalInput");

fn queue_device_change_message(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    post: impl FnOnce(HWND, u32, WPARAM, LPARAM),
) -> bool {
    if msg == WM_INPUT_DEVICE_CHANGE {
        post(hwnd, WM_DEVICE_CHANGE_QUEUED, wparam, lparam);
        true
    } else {
        false
    }
}

unsafe extern "system" fn local_input_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if queue_device_change_message(hwnd, msg, wparam, lparam, |hwnd, queued, wp, lp| {
        // SAFETY: `hwnd` is a live message-only window owned by this pump thread.
        let _ = unsafe { PostMessageW(Some(hwnd), queued, wp, lp) };
    }) {
        return LRESULT(0);
    }
    // SAFETY: arguments are the ones Windows passed to this window procedure.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// The most often `on_input` is called: a moving mouse sends hundreds of events a second.
const NOTICE_EVERY: Duration = Duration::from_millis(100);
const SWITCH_DELAY: Duration = Duration::from_millis(200);
const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Control {
    stopped: bool,
    pump_tid: Option<u32>,
}

/// Watches until dropped.
pub struct Watch {
    control: Arc<(Mutex<Control>, Condvar)>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        {
            let mut guard = self.control.0.lock().unwrap();
            guard.stopped = true;
            if let Some(tid) = guard.pump_tid.take() {
                // SAFETY: posts WM_QUIT to the active pump thread so it exits GetMessageW.
                let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
            }
            self.control.1.notify_all();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Default)]
struct DeviceCache {
    known: HashMap<isize, bool>,
}

impl DeviceCache {
    fn is_local(&mut self, handle: isize, resolve_name: impl FnOnce() -> Option<String>) -> bool {
        if let Some(&local) = self.known.get(&handle) {
            return local;
        }
        let Some(name) = resolve_name() else {
            // Never cache transient `GetRawInputDeviceInfoW` failures or treat them as local.
            return false;
        };
        // A device plugged in later can be given a handle again; a handful of handles at most.
        if self.known.len() >= 64 {
            self.known.clear();
        }
        let local = !hosts_own(&name);
        self.known.insert(handle, local);
        local
    }

    fn handle_device_change(&mut self, wparam: usize, lparam: isize) {
        if wparam == GIDC_REMOVAL as usize || wparam == GIDC_ARRIVAL as usize {
            self.known.remove(&lparam);
        }
    }
}

fn handle_wm_input(
    last: &mut Option<Instant>,
    now: Instant,
    from_local: impl FnOnce() -> bool,
    on_input: impl FnOnce(),
) {
    if last.is_some_and(|at| now.saturating_duration_since(at) < NOTICE_EVERY) {
        return;
    }
    if from_local() {
        *last = Some(now);
        on_input();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PumpOutcome {
    Stopped,
    SwitchDesktop,
    FailedStartup,
    FailedTransient { entered_loop: bool },
}

fn wait_for_retry(control: &(Mutex<Control>, Condvar), delay: Duration) -> bool {
    let mut guard = control.0.lock().unwrap();
    let deadline = Instant::now() + delay;
    while !guard.stopped {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        let (next, _) = control.1.wait_timeout(guard, left).unwrap();
        guard = next;
    }
    false
}

fn run_watcher_loop(
    control: &(Mutex<Control>, Condvar),
    mut run_pump: impl FnMut(
        Option<Instant>,
        DeviceCache,
    ) -> (PumpOutcome, Option<Instant>, DeviceCache),
) {
    let mut last: Option<Instant> = None;
    let mut known = DeviceCache::default();
    let mut backoff = SWITCH_DELAY;
    loop {
        if control.0.lock().unwrap().stopped {
            break;
        }
        let (outcome, next_last, next_known) = run_pump(last, known);
        last = next_last;
        known = next_known;
        match outcome {
            PumpOutcome::Stopped | PumpOutcome::FailedStartup => break,
            PumpOutcome::SwitchDesktop => {
                backoff = SWITCH_DELAY;
                if !wait_for_retry(control, SWITCH_DELAY) {
                    break;
                }
            }
            PumpOutcome::FailedTransient { entered_loop } => {
                if entered_loop {
                    backoff = SWITCH_DELAY;
                }
                let delay = backoff;
                backoff = (backoff * 2).min(MAX_RETRY_BACKOFF);
                if !wait_for_retry(control, delay) {
                    break;
                }
            }
        }
    }
}

/// Calls `on_input` when someone uses the PC's own mouse, at most every
/// [`NOTICE_EVERY`]. Input a program injects never calls it.
pub fn watch(on_input: impl Fn() + Send + 'static) -> Result<Watch> {
    const DESKTOP_CHECK_TIMER: usize = 1;
    let create_window = || -> windows::core::Result<HWND> {
        // SAFETY: Creates and cleans up a message-only window owned by the calling pump thread.
        unsafe {
            let module = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(local_input_wnd_proc),
                hInstance: HINSTANCE(module.0),
                lpszClassName: LOCAL_INPUT_CLASS,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                let err = GetLastError();
                if err != ERROR_CLASS_ALREADY_EXISTS {
                    return Err(windows::core::Error::from_hresult(err.to_hresult()));
                }
            }
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                LOCAL_INPUT_CLASS,
                w!("Rubylight local input"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(HINSTANCE(module.0)),
                None,
            )?;
            if let Err(error) = register(window) {
                let _ = DestroyWindow(window);
                return Err(error);
            }
            let _ = SetTimer(Some(window), DESKTOP_CHECK_TIMER, 2000, None);
            Ok(window)
        }
    };
    let control = Arc::new((Mutex::new(Control::default()), Condvar::new()));
    let thread_control = Arc::clone(&control);
    let on_input = Arc::new(Mutex::new(on_input));
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
    let thread = thread::Builder::new()
        .name("local-input".into())
        .spawn(move || {
            let mut ready_tx = Some(ready_tx);
            run_watcher_loop(&thread_control, |last, known| {
                let desktop_at_start = crate::input::input_desktop_name();
                let pump_control = Arc::clone(&thread_control);
                let pump_input = Arc::clone(&on_input);
                let mut pump_last = last;
                let mut pump_known = known;
                let is_startup = ready_tx.is_some();
                let (pump_ready_tx, pump_ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
                let Ok(pump) = thread::Builder::new()
                    .name("local-input-pump".into())
                    .spawn(move || {
                        let _ = crate::input::follow_input_desktop();
                        // SAFETY: a message-only window owned by this fresh thread.
                        let window = match create_window() {
                            Ok(window) => window,
                            Err(error) => {
                                let _ = pump_ready_tx
                                    .send(Err(format!("registering local input watcher: {error}")));
                                let outcome = if is_startup {
                                    PumpOutcome::FailedStartup
                                } else {
                                    tracing::debug!(
                                        %error,
                                        "local input watcher failed to create window on desktop switch; retrying"
                                    );
                                    PumpOutcome::FailedTransient {
                                        entered_loop: false,
                                    }
                                };
                                return (outcome, pump_last, pump_known);
                            }
                        };
                        {
                            let mut guard = pump_control.0.lock().unwrap();
                            if guard.stopped {
                                drop(guard);
                                // SAFETY: `window` was created on this pump thread and is not yet destroyed.
                                let _ = unsafe { DestroyWindow(window) };
                                let _ = pump_ready_tx.send(Ok(()));
                                return (PumpOutcome::Stopped, pump_last, pump_known);
                            }
                            // SAFETY: reads the calling thread's id.
                            guard.pump_tid = Some(unsafe { GetCurrentThreadId() });
                        }
                        let _ = pump_ready_tx.send(Ok(()));
                        let mut switch_desktop = false;
                        let mut message = MSG::default();
                        // SAFETY: `message` is a local MSG; GetMessageW returns 0 on WM_QUIT and -1 on error.
                        while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
                            if pump_control.0.lock().unwrap().stopped {
                                break;
                            }
                            if message.message == WM_INPUT {
                                handle_wm_input(
                                    &mut pump_last,
                                    Instant::now(),
                                    || {
                                        from_local_device(
                                            HRAWINPUT(message.lParam.0 as *mut _),
                                            &mut pump_known,
                                        )
                                    },
                                    || (pump_input.lock().unwrap())(),
                                );
                            } else if message.message == WM_DEVICE_CHANGE_QUEUED {
                                pump_known.handle_device_change(
                                    message.wParam.0,
                                    message.lParam.0,
                                );
                            } else if message.message == WM_TIMER
                                && message.wParam.0 == DESKTOP_CHECK_TIMER
                            {
                                let current = crate::input::input_desktop_name();
                                if current.is_some()
                                    && desktop_at_start
                                        .as_ref()
                                        .zip(current.as_ref())
                                        .is_none_or(|(a, b)| !a.eq_ignore_ascii_case(b))
                                {
                                    switch_desktop = true;
                                    break;
                                }
                            }
                            // SAFETY: dispatches the message; DefWindowProc frees raw input buffer.
                            unsafe { DispatchMessageW(&message) };
                        }
                        let stopped = {
                            let mut guard = pump_control.0.lock().unwrap();
                            guard.pump_tid = None;
                            guard.stopped
                        };
                        // SAFETY: window was created above on this thread.
                        let _ = unsafe { DestroyWindow(window) };
                        let outcome = if stopped {
                            PumpOutcome::Stopped
                        } else if switch_desktop {
                            PumpOutcome::SwitchDesktop
                        } else {
                            PumpOutcome::FailedTransient { entered_loop: true }
                        };
                        (outcome, pump_last, pump_known)
                    })
                else {
                    let outcome = if let Some(tx) = ready_tx.take() {
                        let _ = tx.send(Err("starting the local input pump".into()));
                        PumpOutcome::FailedStartup
                    } else {
                        PumpOutcome::FailedTransient {
                            entered_loop: false,
                        }
                    };
                    return (outcome, last, DeviceCache::default());
                };
                if let Some(tx) = ready_tx.take() {
                    let result = pump_ready_rx
                        .recv_timeout(Duration::from_secs(5))
                        .unwrap_or_else(|e| Err(e.to_string()));
                    let failed = result.is_err();
                    let _ = tx.send(result);
                    if failed {
                        let _ = pump.join();
                        return (PumpOutcome::FailedStartup, last, DeviceCache::default());
                    }
                }
                match pump.join() {
                    Ok((outcome, next_last, next_known)) => (outcome, next_last, next_known),
                    Err(_) => {
                        let outcome = if thread_control.0.lock().unwrap().stopped {
                            PumpOutcome::Stopped
                        } else {
                            PumpOutcome::FailedTransient {
                                entered_loop: false,
                            }
                        };
                        (outcome, last, DeviceCache::default())
                    }
                }
            });
        })
        .context("starting the local input watcher")?;
    let shutdown = |thread: thread::JoinHandle<()>| {
        {
            let mut guard = control.0.lock().unwrap();
            guard.stopped = true;
            if let Some(tid) = guard.pump_tid.take() {
                // SAFETY: `tid` is the active pump thread's Win32 ID captured from GetCurrentThreadId.
                let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
            }
            control.1.notify_all();
        }
        let _ = thread.join();
    };
    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(Watch {
            control,
            thread: Some(thread),
        }),
        Ok(Err(err)) => {
            shutdown(thread);
            Err(anyhow::Error::msg(err))
        }
        Err(error) => {
            shutdown(thread);
            Err(anyhow::Error::from(error).context("the local input watcher did not start"))
        }
    }
}

/// Raw input for the mouse, also while another window has the focus.
/// Keyboards are not registered: local typing never steals pointer ownership or drops a
/// guest's held keys during shared-keyboard co-op.
fn register(window: HWND) -> windows::core::Result<()> {
    let devices = [
        // Generic desktop page: mouse (2) only, plus device arrival/removal notifications
        // so freed handles are evicted before Windows reuses them.
        RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY,
            hwndTarget: window,
        },
    ];
    // SAFETY: the array lives across the call and its element size is passed.
    unsafe { RegisterRawInputDevices(&devices, size_of::<RAWINPUTDEVICE>() as u32) }
}

/// Whether raw input `input` came from one of the PC's own devices: not `SendInput`'s, which
/// carries no device handle, and not the host's virtual mouse or touchpad, which carry a stream's
/// input (a guest's moves counted as the PC's took its keyboard and mouse back every time).
/// `cache` caches each verified handle's answer.
fn from_local_device(input: HRAWINPUT, cache: &mut DeviceCache) -> bool {
    let Some(device) = device_of(input) else {
        return false;
    };
    cache.is_local(device.0 as isize, || device_name(device))
}

/// Whether raw input device `name` (its interface path, `\\?\HID#VID_1209&PID_52B1&Col01#...`)
/// is one of the host's own virtual devices.
fn hosts_own(name: &str) -> bool {
    use butterpollo_input_policy::virtual_hid::{MOUSE_PRODUCT, TOUCHPAD_PRODUCT, VENDOR};
    use rubylight_vgamepad_proto::profiles::vhid_input::KEYBOARD_PRODUCT_ID;
    let name = name.to_ascii_uppercase();
    [MOUSE_PRODUCT, TOUCHPAD_PRODUCT, KEYBOARD_PRODUCT_ID]
        .iter()
        .any(|product| name.contains(&format!("VID_{VENDOR:04X}&PID_{product:04X}")))
}

/// The device's interface path, or `None` when `GetRawInputDeviceInfoW` fails.
fn device_name(device: windows::Win32::Foundation::HANDLE) -> Option<String> {
    let mut size = 0u32;
    // SAFETY: a null buffer asks for the name's length in characters.
    let query = unsafe { GetRawInputDeviceInfoW(Some(device), RIDI_DEVICENAME, None, &mut size) };
    if query == u32::MAX || size == 0 {
        return None;
    }
    let mut buffer = vec![0u16; size as usize + 1];
    // SAFETY: the buffer holds at least `size` UTF-16 code units.
    let read = unsafe {
        GetRawInputDeviceInfoW(
            Some(device),
            RIDI_DEVICENAME,
            Some(buffer.as_mut_ptr().cast()),
            &mut size,
        )
    };
    if read == u32::MAX {
        return None;
    }
    Some(
        String::from_utf16_lossy(&buffer[..(read as usize).min(buffer.len())])
            .trim_end_matches('\0')
            .to_owned(),
    )
}

/// The device raw input `input` came from; None for `SendInput`'s, which names none.
fn device_of(input: HRAWINPUT) -> Option<windows::Win32::Foundation::HANDLE> {
    let mut header = RAWINPUTHEADER::default();
    let mut size = size_of::<RAWINPUTHEADER>() as u32;
    // SAFETY: reads only the header into a local of the size passed.
    let read = unsafe {
        GetRawInputData(
            input,
            RID_HEADER,
            Some((&raw mut header).cast()),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    (read != u32::MAX && !header.hDevice.is_invalid() && !header.hDevice.0.is_null())
        .then_some(header.hDevice)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hosts_virtual_mouse_touchpad_and_keyboard_are_not_the_pcs_own() {
        assert!(hosts_own(
            r"\\?\HID#VID_1209&PID_52B1&Col01#1&2d595ca7&0&0000#{378de44c-56ef-11d1-bc8c-00a0c91405dd}"
        ));
        assert!(hosts_own(r"\\?\hid#vid_1209&pid_52b2&col02#1&1#{4d1e55b2}"));
        assert!(hosts_own(
            r"\\?\HID#VID_1209&PID_52B3&Col01#1&2d595ca7&0&0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}"
        ));
        assert!(!hosts_own(
            r"\\?\HID#VID_046D&PID_C08B&MI_00#7&1#{378de44c}"
        ));
        assert!(!hosts_own(""), "an unreadable name counts as the PC's own");
    }

    #[test]
    fn device_cache_never_caches_query_errors_and_evicts_on_device_change() {
        let mut cache = DeviceCache::default();
        let handle = 0x1234isize;

        // Transient error (`None`) returns `false` and MUST NOT poison the cache.
        assert!(!cache.is_local(handle, || None));
        assert!(!cache.known.contains_key(&handle));

        // Later successful query of the host's virtual mouse caches `false`.
        assert!(!cache.is_local(handle, || Some(
            r"\\?\HID#VID_1209&PID_52B1&Col01#1&1".to_owned()
        )));
        assert_eq!(cache.known.get(&handle), Some(&false));

        // Unrelated message does not evict; GIDC_REMOVAL evicts so a reused handle re-queries.
        cache.handle_device_change(0, handle);
        assert_eq!(cache.known.get(&handle), Some(&false));
        cache.handle_device_change(GIDC_REMOVAL as usize, handle);
        assert!(!cache.known.contains_key(&handle));

        // Same handle value reused by a physical local mouse resolves to `true` and caches it.
        assert!(cache.is_local(handle, || Some(
            r"\\?\HID#VID_046D&PID_C08B&MI_00#7&1".to_owned()
        )));
        assert_eq!(cache.known.get(&handle), Some(&true));

        // Sent WM_INPUT_DEVICE_CHANGE reposts queued WM_DEVICE_CHANGE_QUEUED for GetMessageW.
        let mut posted = None;
        assert!(queue_device_change_message(
            HWND::default(),
            WM_INPUT_DEVICE_CHANGE,
            WPARAM(GIDC_REMOVAL as usize),
            LPARAM(handle),
            |_, msg, wp, lp| posted = Some((msg, wp.0, lp.0)),
        ));
        assert_eq!(
            posted,
            Some((WM_DEVICE_CHANGE_QUEUED, GIDC_REMOVAL as usize, handle))
        );
        // Once queued, GetMessageW -> handle_device_change evicts the handle.
        if let Some((_, wp, lp)) = posted {
            cache.handle_device_change(wp, lp);
        }
        assert!(!cache.known.contains_key(&handle));
        assert!(!queue_device_change_message(
            HWND::default(),
            WM_DEVICE_CHANGE_QUEUED,
            WPARAM(0),
            LPARAM(0),
            |_, _, _, _| panic!("queued message must fall through to DefWindowProcW"),
        ));
    }

    #[test]
    fn wm_input_throttle_skips_device_lookup_within_notice_window() {
        let t0 = Instant::now();
        let mut last = Some(t0);
        let mut lookups = 0usize;
        let mut notices = 0usize;

        handle_wm_input(
            &mut last,
            t0 + Duration::from_millis(5),
            || {
                lookups += 1;
                true
            },
            || notices += 1,
        );
        assert_eq!(lookups, 0, "throttled WM_INPUT must skip GetRawInputData");
        assert_eq!(notices, 0);

        handle_wm_input(
            &mut last,
            t0 + NOTICE_EVERY,
            || {
                lookups += 1;
                false
            },
            || notices += 1,
        );
        assert_eq!(lookups, 1);
        assert_eq!(notices, 0);
        assert_eq!(last, Some(t0));

        handle_wm_input(
            &mut last,
            t0 + NOTICE_EVERY + Duration::from_millis(1),
            || {
                lookups += 1;
                true
            },
            || notices += 1,
        );
        assert_eq!(lookups, 2);
        assert_eq!(notices, 1);
        assert_eq!(last, Some(t0 + NOTICE_EVERY + Duration::from_millis(1)));
    }

    #[test]
    fn watcher_loop_retries_transient_desktop_switch_errors_and_stops_on_startup_failure() {
        // 1. Initial startup failure exits immediately without retrying.
        let control = (Mutex::new(Control::default()), Condvar::new());
        let mut startup_attempts = 0usize;
        run_watcher_loop(&control, |last, cache| {
            startup_attempts += 1;
            (PumpOutcome::FailedStartup, last, cache)
        });
        assert_eq!(startup_attempts, 1);

        // 2. Desktop-switch transient create_window failure retries and recovers cleanly.
        let control = (Mutex::new(Control::default()), Condvar::new());
        let mut attempts = 0usize;
        run_watcher_loop(&control, |last, cache| {
            attempts += 1;
            let outcome = match attempts {
                1 => PumpOutcome::SwitchDesktop,
                2 => PumpOutcome::FailedTransient {
                    entered_loop: false,
                },
                _ => PumpOutcome::Stopped,
            };
            (outcome, last, cache)
        });
        assert_eq!(attempts, 3);
    }
}
