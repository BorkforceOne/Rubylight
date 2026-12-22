//! Keeps a test's input away from every program on the PC it arrives on.
//!
//! While a [`Catch`] lives, its low-level hooks swallow all keys, buttons, wheel and pointer moves,
//! whoever makes them, and its own window has the focus, so that nothing else reacts to the test's
//! controller. Windows drops a hook that answers too slowly without a word: twice a second an event
//! of our own has to come by both hooks. Whatever ends the catch, the test's host ends first, so
//! nothing it still sends finds the hooks gone. Holding Esc for two seconds ends everything.
use anyhow::{Context, Result, bail};
use std::{
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::SeqCst},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::{
            Diagnostics::ToolHelp::*, LibraryLoader::GetModuleHandleW,
            SystemInformation::GetTickCount64, Threading::*,
        },
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::{BOOL, PCWSTR, w},
};

/// Marks the events by which the hooks prove that they still catch.
const BEAT: usize = 0x5242_4c54;
/// A hook that has caught none of them for this long is gone.
const BEAT_LIMIT_MS: u64 = 1000;
const ESC_HOLD_MS: u64 = 2000;
/// After the host's end: what is still on its way through Windows.
const AFTERMATH: Duration = Duration::from_millis(300);

static ROWS: Mutex<Vec<String>> = Mutex::new(Vec::new());
static KEY_BEAT: AtomicU64 = AtomicU64::new(0);
static MOUSE_BEAT: AtomicU64 = AtomicU64::new(0);
/// When Esc went down, 0 while it is up.
static ESC_SINCE: AtomicU64 = AtomicU64::new(0);
static CLOSED: AtomicBool = AtomicBool::new(false);
/// Keys and clicks that came through to the window in front, which is ours.
static REACHED: AtomicU32 = AtomicU32::new(0);

pub fn unix_us() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |t| t.as_micros())
}

pub fn row(kind: &str, code: u32, down: bool) {
    let row = format!("{},{kind},{code},{}", unix_us(), u8::from(down));
    ROWS.lock().unwrap().push(row);
}

pub fn take_rows() -> Vec<String> {
    std::mem::take(&mut *ROWS.lock().unwrap())
}

fn now_ms() -> u64 {
    // SAFETY: reads a counter.
    unsafe { GetTickCount64() }
}

/// Why a catch ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The run is over, or the time limit has come.
    Told,
    TimeLimit,
    /// Esc was held, or the window was closed.
    ByHand,
    HookGone,
    NotInFront,
}

impl End {
    pub fn exit_code(self) -> i32 {
        match self {
            Self::Told | Self::TimeLimit => 0,
            Self::ByHand => 5,
            Self::HookGone => 6,
            Self::NotInFront => 7,
        }
    }
}

/// What the loop knows at one moment, in milliseconds.
#[derive(Clone, Copy, Debug)]
struct Signs {
    now: u64,
    limit: u64,
    told: bool,
    closed: bool,
    esc_since: u64,
    key_beat: u64,
    mouse_beat: u64,
    /// Since when another window is in front, 0 while ours is.
    behind_since: u64,
}

fn verdict(s: Signs) -> Option<End> {
    let since = |t: u64| if t == 0 { 0 } else { s.now.saturating_sub(t) };
    if s.closed || since(s.esc_since) >= ESC_HOLD_MS {
        Some(End::ByHand)
    } else if s.now.saturating_sub(s.key_beat.min(s.mouse_beat)) > BEAT_LIMIT_MS {
        Some(End::HookGone)
    } else if since(s.behind_since) > 500 {
        Some(End::NotInFront)
    } else if s.told {
        Some(End::Told)
    } else if s.now >= s.limit {
        Some(End::TimeLimit)
    } else {
        None
    }
}

unsafe extern "system" fn key_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        // SAFETY: passes on what a hook may not look at.
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }
    // SAFETY: a low-level keyboard hook's lParam points at KBDLLHOOKSTRUCT.
    let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
    if info.dwExtraInfo == BEAT {
        KEY_BEAT.store(now_ms(), SeqCst);
        return LRESULT(1);
    }
    let down = info.flags.0 & LLKHF_UP.0 == 0;
    if info.vkCode == u32::from(VK_ESCAPE.0) {
        if !down {
            ESC_SINCE.store(0, SeqCst);
        } else if ESC_SINCE.load(SeqCst) == 0 {
            ESC_SINCE.store(now_ms(), SeqCst);
        }
    }
    row("key", info.vkCode, down);
    LRESULT(1)
}

unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code < 0 {
        // SAFETY: passes on what a hook may not look at.
        return unsafe { CallNextHookEx(None, code, wparam, lparam) };
    }
    // SAFETY: a low-level mouse hook's lParam points at MSLLHOOKSTRUCT.
    let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
    if info.dwExtraInfo == BEAT {
        MOUSE_BEAT.store(now_ms(), SeqCst);
        return LRESULT(1);
    }
    let high = info.mouseData >> 16;
    match wparam.0 as u32 {
        WM_XBUTTONDOWN => row("mouse", high, true),
        WM_XBUTTONUP => row("mouse", high, false),
        WM_LBUTTONDOWN => row("click", 1, true),
        WM_LBUTTONUP => row("click", 1, false),
        WM_RBUTTONDOWN => row("click", 2, true),
        WM_RBUTTONUP => row("click", 2, false),
        WM_MBUTTONDOWN => row("click", 3, true),
        WM_MBUTTONUP => row("click", 3, false),
        WM_MOUSEMOVE => row("move", 0, true),
        _ => row("wheel", high, true),
    }
    LRESULT(1)
}

/// Both hooks on a thread that does nothing else. Ends with a WM_QUIT.
fn hook_thread(ready: mpsc::Sender<Result<u32>>) {
    // SAFETY: the hooks are this process's own, are served by this thread's message loop and are
    // removed before it ends.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        let module = GetModuleHandleW(None).ok().map(HINSTANCE::from);
        let hooks = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), module, 0).and_then(|keys| {
            SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), module, 0)
                .map(|mouse| (keys, mouse))
                .inspect_err(|_| {
                    let _ = UnhookWindowsHookEx(keys);
                })
        });
        let (keys, mouse) = match hooks {
            Ok(hooks) => hooks,
            Err(e) => {
                let _ = ready.send(Err(e.into()));
                return;
            }
        };
        let _ = ready.send(Ok(GetCurrentThreadId()));
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            DispatchMessageW(&message);
        }
        let _ = (UnhookWindowsHookEx(keys), UnhookWindowsHookEx(mouse));
    }
}

/// One key release, and one move by a pixel and back, for the hooks to catch. Windows need not show a
/// hook a move by nothing. Were the hooks gone, the pointer would still end where it was.
fn beat() {
    let key = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_F24,
                dwFlags: KEYEVENTF_KEYUP,
                dwExtraInfo: BEAT,
                ..Default::default()
            },
        },
    };
    let mouse = |dx| INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dwFlags: MOUSEEVENTF_MOVE,
                dwExtraInfo: BEAT,
                ..Default::default()
            },
        },
    };
    // SAFETY: three complete INPUTs of the size given.
    unsafe { SendInput(&[key, mouse(1), mouse(-1)], size_of::<INPUT>() as i32) };
}

const TEXT: PCWSTR = w!("Rubylight test is running. Hold Esc for 2 seconds to stop.");

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_PAINT => {
            let mut paint = PAINTSTRUCT::default();
            // SAFETY: painting our own window between BeginPaint and EndPaint; the font is a stock one.
            unsafe {
                let context = BeginPaint(window, &mut paint);
                let mut area = RECT::default();
                let _ = GetClientRect(window, &mut area);
                SetBkMode(context, TRANSPARENT);
                SelectObject(context, GetStockObject(DEFAULT_GUI_FONT));
                let mut text: Vec<u16> = TEXT.as_wide().to_vec();
                DrawTextW(
                    context,
                    &mut text,
                    &mut area,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                );
                let _ = EndPaint(window, &paint);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            CLOSED.store(true, SeqCst);
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_CHAR | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN
        | WM_XBUTTONDOWN | WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            REACHED.fetch_add(1, SeqCst);
            row("reached", message, true);
            LRESULT(0)
        }
        // SAFETY: the default handling of our own window.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// The 1080p monitor, the only one tests may use on a PC that has more than one; on a PC with a single monitor, that one.
fn pick(found: &[RECT]) -> Option<RECT> {
    let full_hd = |r: &&RECT| (r.right - r.left, r.bottom - r.top) == (1920, 1080);
    let single = (found.len() == 1).then(|| found.first()).flatten();
    found.iter().find(full_hd).or(single).copied()
}

fn monitor() -> Result<RECT> {
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, found: LPARAM) -> BOOL {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` has its size set; `found` is the vector passed below, which outlives this.
        unsafe {
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                (*(found.0 as *mut Vec<RECT>)).push(info.rcMonitor);
            }
        }
        true.into()
    }
    let mut found: Vec<RECT> = Vec::new();
    // SAFETY: the callback gets the vector that outlives the call.
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut found as isize));
    }
    pick(&found).context("no 1080p monitor")
}

fn open_window() -> Result<HWND> {
    let area = monitor()?;
    let class = w!("RubylightInputCatch");
    // SAFETY: registers and creates our own window; class name and text are static.
    unsafe {
        let module = HINSTANCE::from(GetModuleHandleW(None)?);
        let info = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: module,
            lpszClassName: class,
            hbrBackground: HBRUSH(GetStockObject(WHITE_BRUSH).0),
            ..Default::default()
        };
        if RegisterClassW(&info) == 0 {
            bail!("RegisterClassW: {}", windows::core::Error::from_thread());
        }
        let (width, height) = (720, 90);
        let window = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class,
            TEXT,
            WS_POPUP | WS_BORDER | WS_VISIBLE,
            area.left + (area.right - area.left - width) / 2,
            area.top + 40,
            width,
            height,
            None,
            None,
            Some(module),
            None,
        )?;
        Ok(window)
    }
}

fn pump() {
    let mut message = MSG::default();
    // SAFETY: this thread's own message queue.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&message);
        }
    }
}

fn last_input() -> u32 {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` has its size set.
    unsafe {
        let _ = GetLastInputInfo(&mut info);
    }
    info.dwTime
}

/// The test's host and all it started, ended before the hooks go.
struct Host {
    pid: u32,
    /// Kept open so that nobody else can get its number.
    _root: OwnedHandle,
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: opened by us and closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// `root` and all its descendants among (process, parent) pairs.
fn family(root: u32, all: &[(u32, u32)]) -> Vec<u32> {
    let mut found = vec![root];
    let mut at = 0;
    while at < found.len() {
        let parent = found[at];
        for &(pid, _) in all.iter().filter(|&&(pid, of)| of == parent && pid != of) {
            if !found.contains(&pid) {
                found.push(pid);
            }
        }
        at += 1;
    }
    found
}

fn processes() -> Vec<(u32, u32)> {
    let mut all = Vec::new();
    // SAFETY: a snapshot handle closed below, and an entry with its size set.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return all;
        };
        let snapshot = OwnedHandle(snapshot);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot.0, &mut entry).is_ok();
        while more {
            all.push((entry.th32ProcessID, entry.th32ParentProcessID));
            more = Process32NextW(snapshot.0, &mut entry).is_ok();
        }
    }
    all
}

impl Host {
    fn hold(pid: u32) -> Result<Self> {
        // SAFETY: opens a process by number; the handle is owned.
        let root = unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid) }
            .with_context(|| format!("the test's host, process {pid}"))?;
        Ok(Self {
            pid,
            _root: OwnedHandle(root),
        })
    }

    fn end(&self) {
        for pid in family(self.pid, &processes()) {
            // SAFETY: a process of the test, ended and waited for; the handle is owned.
            unsafe {
                if let Ok(process) =
                    OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, pid)
                {
                    let process = OwnedHandle(process);
                    let _ = TerminateProcess(process.0, 1);
                    WaitForSingleObject(process.0, 3000);
                }
            }
        }
    }
}

pub struct Catch {
    window: HWND,
    hooks: u32,
    thread: Option<std::thread::JoinHandle<()>>,
    host: Host,
    limit: u64,
    told: PathBuf,
    alive: PathBuf,
    origin: POINT,
    behind_since: u64,
    beaten: u64,
    /// How far the pointer ever was from where it stood, in pixels.
    pub pointer_moved: i32,
}

impl Catch {
    /// Shows the window for three seconds, then catches. Refuses when somebody types or moves the
    /// mouse in that time. `out` with `.stop` behind it ends the catch, with `.alive` it shows that
    /// the hooks still work.
    pub fn start(host: u32, seconds: u64, out: &str) -> Result<Self> {
        let host = Host::hold(host)?;
        let window = open_window()?;
        let (before, until) = (last_input(), Instant::now() + Duration::from_secs(3));
        while Instant::now() < until {
            pump();
            if last_input() != before {
                bail!("somebody is using this PC");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // Windows lets a process take the focus when the last input was its own. Behind the hooks no
        // input counts any more, so this comes before them.
        for _ in 0..50 {
            // SAFETY: our own window.
            if unsafe { GetForegroundWindow() } == window {
                break;
            }
            beat();
            // SAFETY: our own window.
            unsafe {
                let _ = SetForegroundWindow(window);
            }
            std::thread::sleep(Duration::from_millis(20));
            pump();
        }
        let (ready, is_ready) = mpsc::channel();
        let thread = std::thread::spawn(move || hook_thread(ready));
        let hooks = is_ready.recv().context("the hook thread ended")??;
        let mut origin = POINT::default();
        // SAFETY: writes to the point given.
        unsafe { GetCursorPos(&mut origin)? };
        let now = now_ms();
        let mut catch = Self {
            window,
            hooks,
            thread: Some(thread),
            host,
            limit: now + seconds * 1000,
            told: format!("{out}.stop").into(),
            alive: format!("{out}.alive").into(),
            origin,
            behind_since: 0,
            beaten: 0,
            pointer_moved: 0,
        };
        let _ = std::fs::remove_file(&catch.told);
        KEY_BEAT.store(0, SeqCst);
        MOUSE_BEAT.store(0, SeqCst);
        for _ in 0..20 {
            beat();
            // SAFETY: our own window.
            unsafe {
                let _ = SetForegroundWindow(window);
            }
            std::thread::sleep(Duration::from_millis(50));
            pump();
            if KEY_BEAT.load(SeqCst) != 0 && MOUSE_BEAT.load(SeqCst) != 0 && catch.in_front() {
                return Ok(catch);
            }
        }
        let why = format!(
            "keys caught {}, mouse caught {}, in front {}",
            KEY_BEAT.load(SeqCst) != 0,
            MOUSE_BEAT.load(SeqCst) != 0,
            catch.in_front()
        );
        catch.finish();
        bail!("cannot catch everything: {why}")
    }

    fn in_front(&self) -> bool {
        // SAFETY: reads which window is in front.
        unsafe { GetForegroundWindow() == self.window }
    }

    /// One turn of the loop, about every ten milliseconds.
    pub fn turn(&mut self) -> Option<End> {
        pump();
        let now = now_ms();
        if now - self.beaten >= 250 {
            self.beaten = now;
            beat();
            let _ = std::fs::write(&self.alive, unix_us().to_string());
            let mut at = POINT::default();
            // SAFETY: writes to the point given.
            if unsafe { GetCursorPos(&mut at) }.is_ok() {
                let far = (at.x - self.origin.x)
                    .abs()
                    .max((at.y - self.origin.y).abs());
                self.pointer_moved = self.pointer_moved.max(far);
            }
        }
        if self.in_front() {
            self.behind_since = 0;
        } else {
            if self.behind_since == 0 {
                self.behind_since = now;
                row("front", 0, false);
            }
            // SAFETY: our own window.
            unsafe {
                let _ = SetForegroundWindow(self.window);
            }
        }
        let end = verdict(Signs {
            now,
            limit: self.limit,
            told: self.told.exists(),
            closed: CLOSED.load(SeqCst),
            esc_since: ESC_SINCE.load(SeqCst),
            key_beat: KEY_BEAT.load(SeqCst),
            mouse_beat: MOUSE_BEAT.load(SeqCst),
            behind_since: self.behind_since,
        });
        std::thread::sleep(Duration::from_millis(10));
        end
    }

    pub fn reached(&self) -> u32 {
        REACHED.load(SeqCst)
    }

    /// Ends the host, waits for what is still on its way, then lets go of keyboard and mouse.
    pub fn finish(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        self.host.end();
        std::thread::sleep(AFTERMATH);
        pump();
        // SAFETY: the hook thread's own number, and our own window.
        unsafe {
            let _ = PostThreadMessageW(self.hooks, WM_QUIT, WPARAM(0), LPARAM(0));
            let _ = thread.join();
            let _ = DestroyWindow(self.window);
        }
        let _ = std::fs::remove_file(&self.alive);
    }
}

impl Drop for Catch {
    fn drop(&mut self) {
        self.finish();
    }
}

/// Ends the process at the latest `seconds` from now, whatever hangs: with it go the hooks.
pub fn last_resort(host: u32, seconds: u64) {
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(seconds));
        if let Ok(host) = Host::hold(host) {
            host.end();
        }
        std::process::exit(8);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet() -> Signs {
        Signs {
            now: 10_000,
            limit: 60_000,
            told: false,
            closed: false,
            esc_since: 0,
            key_beat: 9_800,
            mouse_beat: 9_800,
            behind_since: 0,
        }
    }

    #[test]
    fn beside_a_second_monitor_only_the_1080p_one_is_taken() {
        let screen = |left, width, height| RECT {
            left,
            top: 0,
            right: left + width,
            bottom: height,
        };
        let (wide, full_hd) = (screen(0, 5120, 1440), screen(5120, 1920, 1080));
        let (laptop, other) = (screen(0, 1600, 900), screen(1600, 2560, 1440));
        assert_eq!(pick(&[wide, full_hd]), Some(full_hd));
        assert_eq!(pick(&[laptop]), Some(laptop));
        assert_eq!(pick(&[laptop, other]), None);
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn a_catch_goes_on_only_while_every_sign_is_good() {
        assert_eq!(verdict(quiet()), None);
        let end = |change: fn(&mut Signs)| {
            let mut signs = quiet();
            change(&mut signs);
            verdict(signs)
        };
        assert_eq!(end(|s| s.key_beat = 8_900), Some(End::HookGone));
        assert_eq!(end(|s| s.mouse_beat = 8_900), Some(End::HookGone));
        assert_eq!(end(|s| s.esc_since = 8_500), None);
        assert_eq!(end(|s| s.esc_since = 8_000), Some(End::ByHand));
        assert_eq!(end(|s| s.closed = true), Some(End::ByHand));
        assert_eq!(end(|s| s.behind_since = 9_700), None);
        assert_eq!(end(|s| s.behind_since = 9_400), Some(End::NotInFront));
        assert_eq!(end(|s| s.told = true), Some(End::Told));
        assert_eq!(end(|s| s.now = 60_000), Some(End::HookGone));
        assert_eq!(end(|s| s.limit = 10_000), Some(End::TimeLimit));
    }

    #[test]
    fn a_host_ends_with_all_it_started_and_nothing_else() {
        let all = [(10, 1), (11, 10), (12, 11), (20, 1), (0, 0), (21, 20)];
        assert_eq!(family(10, &all), [10, 11, 12]);
        assert_eq!(family(12, &all), [12]);
        assert_eq!(family(0, &all), [0]);
    }
}
