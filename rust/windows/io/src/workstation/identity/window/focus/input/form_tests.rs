//! Types into a real classic dialog, with the same checks around every event as in Work.

use super::super::FocusPin;
use super::*;
use crate::workstation::identity::WorkerIdentity;
use std::{
    cell::RefCell,
    sync::{Arc, Mutex, mpsc},
};
use windows::{
    Win32::{
        Foundation::{HWND, LRESULT, RECT},
        System::{
            LibraryLoader::GetModuleHandleW,
            Threading::{AttachThreadInput, GetCurrentThreadId},
        },
        UI::Input::KeyboardAndMouse::{GetFocus, ReleaseCapture, SetCapture, SetFocus},
    },
    core::{HSTRING, PCWSTR, w},
};

const A: u16 = 0x04;
const B: u16 = 0x05;
const C: u16 = 0x06;
const N: u16 = 0x11;
const CTRL: u16 = 0xe0;
const SHIFT: u16 = 0xe1;
const ALT: u16 = 0xe2;

const FOCUS: u32 = WM_APP;
const BUSY: u32 = WM_APP + 1;
const REPLACE: u32 = WM_APP + 2;
const CAPTURE: u32 = WM_APP + 3;
const HANG: u32 = WM_APP + 4;
const LEAVE: u32 = WM_APP + 5;
const ACTIVATE: u32 = WM_APP + 6;
const READ: u32 = WM_APP + 7;
/// Longer than the host waits between two looks at what is held.
const PAUSE: Duration = Duration::from_millis(60);

thread_local! {
    static BETWEEN_THE_LOOKS: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::default();
    /// Where the thread of a form says that it came to a `READ`.
    static HAS_READ: RefCell<Option<mpsc::Sender<()>>> = RefCell::default();
}

/// The input calls this after the first look at a target and before the second one. What a test
/// has left there happens now, once.
pub(super) fn between_the_looks() {
    if let Some(happens) = BETWEEN_THE_LOOKS.take() {
        happens();
    }
}

/// A button or a turn of the wheel as a window got it: the window, the message and the point.
type Click = (usize, u32, (i32, i32));

/// A dialog with two fields and a default button that closes it.
struct Form {
    dialog: usize,
    first: usize,
    second: usize,
    /// Each key that a control read: the control, whether it went down, and which one.
    read: Arc<Mutex<Vec<(usize, bool, usize)>>>,
    clicked: Arc<Mutex<Vec<Click>>>,
    has_read: mpsc::Receiver<()>,
    running: Option<std::thread::JoinHandle<()>>,
    _pointer: AtRest,
}

unsafe extern "system" fn answer(dialog: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: windows of this very thread, and the parameters of this very call.
    unsafe {
        match message {
            FOCUS => return LRESULT(GetFocus().0 as isize),
            BUSY => std::thread::sleep(Duration::from_millis(w.0 as u64)),
            // One control goes, and another one takes the mouse and the focus.
            REPLACE => {
                let next = hwnd_of(l.0 as usize);
                let _ = SetFocus(Some(next));
                SetCapture(next);
                let _ = DestroyWindow(hwnd_of(w.0));
                return LRESULT(0);
            }
            CAPTURE => {
                SetCapture(hwnd_of(w.0));
                return LRESULT(0);
            }
            // The focus has moved on, and the window that had the mouse still has it for a moment.
            LEAVE => {
                let _ = SetFocus(Some(hwnd_of(w.0)));
                SetCapture(hwnd_of(l.0 as usize));
                std::thread::sleep(PAUSE);
                let _ = ReleaseCapture();
                return LRESULT(0);
            }
            HANG => loop {
                std::thread::park();
            },
            ACTIVATE => return LRESULT(SetForegroundWindow(hwnd_of(w.0)).as_bool() as isize),
            READ => {
                let _ = HAS_READ.with_borrow(|test| test.as_ref().map(|test| test.send(())));
            }
            WM_COMMAND if w.0 & 0xffff == IDOK.0 as usize => {
                let _ = DestroyWindow(dialog);
                return LRESULT(0);
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => {}
        }
        DefDlgProcW(dialog, message, w, l)
    }
}

/// As long as one is there, the pointer of this PC rests in a corner that no form covers. A list
/// that opens under it would mark the line there.
struct AtRest;

/// How many there are, and where the pointer was before the first one.
static AT_REST: Mutex<(usize, (i32, i32))> = Mutex::new((0, (0, 0)));

impl AtRest {
    fn new() -> Self {
        let mut rests = AT_REST.lock().unwrap();
        if rests.0 == 0 {
            rests.1 = pointer();
            set_pointer((2, 2));
        }
        rests.0 += 1;
        Self
    }
}

impl Drop for AtRest {
    fn drop(&mut self) {
        let mut rests = AT_REST.lock().unwrap();
        rests.0 -= 1;
        if rests.0 == 0 {
            set_pointer(rests.1);
        }
    }
}

fn pointer() -> (i32, i32) {
    let mut at = POINT::default();
    // SAFETY: fills a live local.
    unsafe { GetCursorPos(&mut at) }.unwrap();
    (at.x, at.y)
}

fn set_pointer((x, y): (i32, i32)) {
    // SAFETY: moves the pointer of the PC that runs this test.
    let _ = unsafe { SetCursorPos(x, y) };
}

impl Form {
    fn open() -> Self {
        Self::open_with(|_| {})
    }

    /// `more` runs in the form's own thread and adds to the form.
    fn open_with(more: impl FnOnce(HWND) + Send + 'static) -> Self {
        let _pointer = AtRest::new();
        let (ready, opened) = mpsc::channel();
        let read = Arc::<Mutex<Vec<_>>>::default();
        let clicked = Arc::<Mutex<Vec<_>>>::default();
        let (reads, clicks) = (read.clone(), clicked.clone());
        let (reached, has_read) = mpsc::channel();
        let running = std::thread::spawn(move || {
            HAS_READ.set(Some(reached));
            // SAFETY: windows and messages of this thread alone, all with live locals.
            unsafe {
                let instance = GetModuleHandleW(None).unwrap().into();
                let class = w!("RubylightFormTest");
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(answer),
                    // What `DefDlgProcW` needs for itself.
                    cbWndExtra: DLGWINDOWEXTRA as i32,
                    hInstance: instance,
                    lpszClassName: class,
                    ..Default::default()
                });
                let make = |class: PCWSTR, text, style, [x, y, width, height]: [i32; 4], id, of| {
                    CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        class,
                        &HSTRING::from(text),
                        WS_VISIBLE | style,
                        x,
                        y,
                        width,
                        height,
                        of,
                        Some(HMENU(id as *mut _)),
                        Some(instance),
                        None,
                    )
                    .unwrap()
                };
                let style = WS_POPUP | WS_CAPTION | WS_SYSMENU;
                let dialog = make(class, "Form", style, [80, 80, 320, 200], 0usize, None);
                let field = WS_CHILD | WS_TABSTOP | WS_BORDER;
                let within = Some(dialog);
                let first = make(w!("EDIT"), "", field, [10, 10, 200, 24], 10, within);
                make(
                    w!("STATIC"),
                    "&Name",
                    WS_CHILD,
                    [10, 40, 60, 20],
                    11,
                    within,
                );
                let second = make(w!("EDIT"), "", field, [10, 60, 200, 24], 12, within);
                let default = WS_CHILD | WS_TABSTOP | WINDOW_STYLE(BS_DEFPUSHBUTTON as u32);
                let ok = IDOK.0 as usize;
                make(w!("BUTTON"), "OK", default, [10, 100, 80, 24], ok, within);
                SendMessageW(dialog, DM_SETDEFID, Some(WPARAM(ok)), None);
                more(dialog);

                // Only a thread that shares its input with the window in front may take over.
                let own = GetCurrentThreadId();
                let front = GetWindowThreadProcessId(GetForegroundWindow(), None);
                let joined = front != own && AttachThreadInput(own, front, true).as_bool();
                let _ = BringWindowToTop(dialog);
                let _ = SetForegroundWindow(dialog);
                if joined {
                    let _ = AttachThreadInput(own, front, false);
                }
                let _ = SetFocus(Some(first));
                ready
                    .send([dialog, first, second].map(|w| w.0 as usize))
                    .unwrap();
                let mut message = MSG::default();
                while GetMessageW(&mut message, None, 0, 0).as_bool() {
                    let down = message.message == WM_KEYDOWN;
                    if down || message.message == WM_KEYUP {
                        let key = (message.hwnd.0 as usize, down, message.wParam.0);
                        reads.lock().unwrap().push(key);
                    }
                    // Without moves, as Windows makes some of its own.
                    let buttons = WM_LBUTTONDOWN..=WM_MOUSELAST;
                    let at_the_frame = WM_NCLBUTTONDOWN..=WM_NCXBUTTONDBLCLK;
                    let kind = message.message;
                    if buttons.contains(&kind) || at_the_frame.contains(&kind) {
                        let [x, y] = [0, 16].map(|half| (message.lParam.0 >> half) as i16 as i32);
                        let click = (message.hwnd.0 as usize, kind, (x, y));
                        clicks.lock().unwrap().push(click);
                    }
                    if !IsDialogMessageW(dialog, &message).as_bool() {
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
            }
        });
        let [dialog, first, second] = opened.recv().unwrap();
        std::thread::sleep(PAUSE);
        // SAFETY: takes no arguments and only reads which window is in front.
        let front = unsafe { GetForegroundWindow() }.0 as usize;
        assert_eq!(front, dialog, "the form isn't in front");
        Self {
            dialog,
            first,
            second,
            read,
            clicked,
            has_read,
            running: Some(running),
            _pointer,
        }
    }

    fn ask(&self, window: usize, message: u32, w: usize, l: isize) -> isize {
        // SAFETY: a message with valid parameters to this test's own window.
        unsafe { SendMessageW(hwnd_of(window), message, Some(WPARAM(w)), Some(LPARAM(l))) }.0
    }

    fn text(&self, field: usize) -> String {
        let mut text = [0u16; 64];
        let length = self.ask(field, WM_GETTEXT, text.len(), text.as_mut_ptr() as isize);
        String::from_utf16_lossy(&text[..length as usize])
    }

    /// It reads nothing for a moment, from now on.
    fn keep_busy(&self, milliseconds: usize) {
        let form = Some(hwnd_of(self.dialog));
        // SAFETY: a message without pointers to this test's own window.
        unsafe { PostMessageW(form, BUSY, WPARAM(milliseconds), LPARAM(0)) }.unwrap();
        std::thread::sleep(Duration::from_millis(5));
    }

    fn texts(&self) -> [String; 2] {
        std::thread::sleep(PAUSE);
        [self.text(self.first), self.text(self.second)]
    }

    /// Until it has read all that was posted before. It may be busy for longer than a `PAUSE`.
    fn reads_all(&self) {
        let form = Some(hwnd_of(self.dialog));
        // SAFETY: a message without pointers to this test's own window.
        unsafe { PostMessageW(form, READ, WPARAM(0), LPARAM(0)) }.unwrap();
        self.has_read.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    /// What its windows got from the mouse since the last call.
    fn clicks(&self) -> Vec<Click> {
        self.reads_all();
        std::mem::take(&mut self.clicked.lock().unwrap())
    }

    fn has_focus(&self, field: usize) -> bool {
        self.ask(self.dialog, FOCUS, 0, 0) == field as isize
    }

    fn exists(&self) -> bool {
        // SAFETY: takes the handle by value and only looks it up.
        unsafe { IsWindow(Some(hwnd_of(self.dialog))) }.as_bool()
    }
}

impl Drop for Form {
    fn drop(&mut self) {
        if self.exists() && !std::thread::panicking() {
            self.ask(self.dialog, WM_COMMAND, IDOK.0 as usize, 0);
        }
        if let Some(running) = self.running.take().filter(|_| !std::thread::panicking()) {
            running.join().unwrap();
        }
    }
}

/// One input route, as the worker keeps it: a pin from the first press to the last release,
/// checked before and after every event and in between.
struct Work {
    window: BoundWindow,
    input: WindowInput,
    keys: Vec<u16>,
    keyboard: Option<FocusPin>,
    pointer: Option<FocusPin>,
    /// Where the window lies on the full desktop, if that is what the device shows.
    desktop: Option<(i32, i32)>,
}

impl Work {
    fn new(form: &Form) -> Self {
        let (worker, program) = WorkerIdentity::of_this_test().unwrap();
        let window = worker.bind_window(&program, form.dialog).unwrap();
        let input = window.private_input().unwrap();
        Self {
            window,
            input,
            keys: vec![],
            keyboard: None,
            pointer: None,
            desktop: None,
        }
    }

    /// The same with the whole screen in the picture instead of the window alone.
    fn on_the_desktop(form: &Form) -> Self {
        let mut work = Self::new(form);
        work.input = work.window.private_input().unwrap().for_monitor((0, 0));
        work.desktop = Some(work.window.client_origin());
        work
    }

    /// Points count from the corner of the picture, and here from the corner of the window. On
    /// the full desktop they may also lie left of it or above it, as negative numbers.
    fn point(&self, (x, y): (u32, u32)) -> (u32, u32) {
        let (left, top) = self.desktop.unwrap_or_default();
        (x.wrapping_add_signed(left), y.wrapping_add_signed(top))
    }

    fn in_the_picture(&self, mut event: Event) -> Event {
        if let Event::Move { x, y } | Event::Button { x, y, .. } | Event::Wheel { x, y, .. } =
            &mut event
        {
            (*x, *y) = self.point((*x, *y));
        }
        event
    }

    #[track_caller]
    fn pin_pointer(&self, at: (u32, u32)) -> Result<FocusPin> {
        self.uncovered(at);
        let (x, y) = self.point(at);
        match self.desktop {
            None => self.window.pin_pointer_target(x, y),
            Some(_) => self.window.pin_desktop_pointer((0, 0), x, y),
        }
    }

    /// Another program's window over the form gets its clicks, and that says nothing about the input.
    /// Windows does that by itself: its firewall asks about each fresh test program that opens a port,
    /// and dims the whole screen until somebody answers.
    #[track_caller]
    fn uncovered(&self, (x, y): (u32, u32)) {
        let (width, height) = self.window.size();
        if x >= width || y >= height {
            return;
        }
        let (left, top) = self.window.client_origin();
        let at = POINT {
            x: left + x as i32,
            y: top + y as i32,
        };
        let (mut class, mut owner) = ([0u16; 64], 0);
        // SAFETY: a look at whatever window is there, into live locals.
        let length = unsafe {
            let over = WindowFromPoint(at);
            GetWindowThreadProcessId(over, Some(&mut owner));
            GetClassNameW(over, &mut class)
        };
        assert!(
            owner == 0 || owner == std::process::id(),
            "a {:?} window of process {owner} lies over the form",
            String::from_utf16_lossy(&class[..length as usize])
        );
    }

    fn pinned(&self, at: Option<(u32, u32)>) -> bool {
        // On the full desktop the pin is about the window, wherever the pointer goes.
        let at = at.filter(|_| self.desktop.is_none());
        self.keyboard
            .as_ref()
            .is_none_or(|pin| pin.recheck().is_ok())
            && self.pointer.as_ref().is_none_or(|pin| match at {
                Some((x, y)) => pin.recheck_pointer(x, y).is_ok(),
                None => pin.recheck().is_ok(),
            })
    }

    /// Whether the event arrived and the route still stands.
    fn send(&mut self, event: Event) -> bool {
        self.send_at_once(event) && self.stands()
    }

    /// The target of an event, looked for anew, also while a key or a button is down. On the
    /// full desktop even the window is.
    fn target(&mut self, at: Option<(u32, u32)>) -> Result<FocusPin> {
        if self.desktop.is_some() {
            self.window = self.window.worker.desktop_foreground()?;
        }
        match at {
            // With a button down the pointer may go anywhere on the full desktop.
            Some(at) if self.desktop.is_none() || self.pointer.is_none() => self.pin_pointer(at),
            _ => self.window.pin_keyboard_target(),
        }
    }

    /// The same without giving the program any time.
    fn send_at_once(&mut self, event: Event) -> bool {
        let at = match event {
            Event::Move { x, y } | Event::Button { x, y, .. } | Event::Wheel { x, y, .. } => {
                Some((x, y))
            }
            _ => None,
        };
        let Ok(target) = self.target(at) else {
            return false;
        };
        let held = match at {
            None => &mut self.keyboard,
            Some(_) => &mut self.pointer,
        };
        held.get_or_insert(target);
        let sent = self.pinned(at)
            && self.input.deliver(self.in_the_picture(event)) == Ok(true)
            && self.pinned(at);
        match event {
            Event::Key { code, down: true } => self.keys.push(code),
            Event::Key { code, .. } => self.keys.retain(|&held| held != code),
            Event::Button { down: false, .. } | Event::Wheel { .. } => self.pointer = None,
            _ => {}
        }
        if self.keys.is_empty() {
            self.keyboard = None;
        }
        sent
    }

    /// The look at what is held, once the program had time for it.
    fn stands(&mut self) -> bool {
        std::thread::sleep(PAUSE);
        self.pinned(None) && self.input.recheck_input() == Ok(true)
    }

    #[track_caller]
    fn chord(&mut self, codes: &[u16]) {
        for (codes, down) in [
            (codes.to_vec(), true),
            (codes.iter().rev().copied().collect(), false),
        ] {
            for code in codes {
                assert!(
                    self.send(Event::Key { code, down }),
                    "key {code:#x}, {down}"
                );
            }
        }
    }

    /// The middle of a control, as a point of the window.
    fn middle(&self, control: usize) -> (u32, u32) {
        let mut area = RECT::default();
        // SAFETY: fills a live local with the place of this test's own window.
        unsafe { GetWindowRect(hwnd_of(control), &mut area) }.unwrap();
        let (left, top) = self.window.client_origin();
        (
            ((area.left + area.right) / 2 - left) as u32,
            ((area.top + area.bottom) / 2 - top) as u32,
        )
    }

    fn button(&mut self, (x, y): (u32, u32), down: bool) -> bool {
        self.send(Event::Button {
            x,
            y,
            button: 1,
            down,
        })
    }

    #[track_caller]
    fn click(&mut self, at: (u32, u32)) {
        for down in [true, false] {
            assert!(self.button(at, down), "button {down} at {at:?}");
        }
    }
}

mod desktop;
mod lists;
mod owned;

#[test]
fn typing_goes_on_wherever_the_keyboard_moves_the_focus() {
    let form = Form::open();
    let mut work = Work::new(&form);
    work.chord(&[A]);
    work.chord(&[TAB]);
    assert!(form.has_focus(form.second));
    work.chord(&[SHIFT, B]);
    assert_eq!(form.texts(), ["a", "B"]);

    // Back with Shift, which is still held for the letter.
    for code in [TAB, C] {
        assert!(work.send(Event::Key {
            code: SHIFT,
            down: true
        }));
        work.chord(&[code]);
    }
    assert!(work.send(Event::Key {
        code: SHIFT,
        down: false
    }));
    assert_eq!(form.texts(), ["C", "B"]);

    // The label names a letter for its field.
    work.chord(&[ALT, N]);
    assert!(form.has_focus(form.second));
    work.chord(&[A]);
    assert_eq!(form.texts(), ["C", "a"]);

    // Three presses of Tab with Shift held come around to the same place.
    assert!(work.send(Event::Key {
        code: SHIFT,
        down: true
    }));
    for _ in 0..3 {
        work.chord(&[TAB]);
    }
    assert!(work.send(Event::Key {
        code: SHIFT,
        down: false
    }));
    assert!(form.has_focus(form.second));

    // Enter closes the form. That ends the route, and nothing is left behind.
    let enter = Event::Key {
        code: ENTER,
        down: true,
    };
    assert!(!work.send(enter));
    std::thread::sleep(PAUSE);
    assert!(!form.exists());
    work.input.release().unwrap();
}

#[test]
fn a_held_key_comes_up_in_the_field_that_the_focus_left() {
    let form = Form::open();
    let mut work = Work::new(&form);
    let [a, tab] = [A, TAB].map(|code| Event::Key { code, down: true });
    assert!(work.send(a));
    let (first, second, key) = (form.first, form.second, 0x41);
    let of_the_key = || {
        let read = form.read.lock().unwrap();
        let read = read.iter().filter(|read| read.2 == key);
        read.map(|&(at, down, _)| (at, down)).collect::<Vec<_>>()
    };
    assert_eq!(of_the_key(), [(first, true)]);
    // Tab moves the focus. Nobody lets go of the key yet, but the first field must not keep it.
    assert!(work.send(tab));
    assert!(form.has_focus(second));
    // The program may answer that before it has read the release.
    assert!(work.stands());
    assert_eq!(of_the_key(), [(first, true), (first, false)]);
    // It comes up for good where the focus is by then.
    assert!(work.send(Event::Key {
        code: A,
        down: false
    }));
    assert_eq!(of_the_key()[2..], [(second, false)]);
    work.input.release().unwrap();
}

#[test]
fn typing_goes_on_in_the_field_that_was_clicked() {
    let form = Form::open();
    let mut work = Work::new(&form);
    work.chord(&[A]);
    let second = work.middle(form.second);
    assert!(
        work.button(second, true),
        "the field took the focus and the mouse"
    );
    // The pointer leaves the field while the button is held, as when text is selected.
    let (x, y) = work.middle(form.first);
    assert!(work.send(Event::Move { x, y }));
    assert!(work.button((x, y), false));
    assert!(form.has_focus(form.second));
    work.chord(&[B]);
    assert_eq!(form.texts(), ["a", "b"]);

    // Ctrl stays held while a click moves the focus, and works in the other field.
    assert!(work.send(Event::Key {
        code: CTRL,
        down: true
    }));
    let first = work.middle(form.first);
    assert!(work.button(first, true) && work.button(first, false));
    assert!(work.send(Event::Key {
        code: CTRL,
        down: false
    }));
    assert!(form.has_focus(form.first));
    work.chord(&[C]);
    assert!(["ca", "ac"].contains(&form.texts()[0].as_str()));
}

#[test]
fn another_window_in_front_ends_the_route_and_gets_nothing() {
    let form = Form::open();
    let mut work = Work::new(&form);
    for code in [SHIFT, A] {
        assert!(work.send(Event::Key { code, down: true }));
    }
    let other = Form::open();
    assert!(!work.stands());
    assert!(!work.send(Event::Key {
        code: B,
        down: true
    }));
    work.input.release().unwrap();
    assert_eq!(form.texts(), ["A", ""]);
    assert_eq!(other.texts(), ["", ""]);
}

#[test]
fn what_comes_right_behind_a_tab_or_a_click_goes_where_they_lead() {
    let form = Form::open();
    let mut work = Work::new(&form);
    let press = |work: &mut Work, code| {
        for down in [true, false] {
            assert!(work.send_at_once(Event::Key { code, down }));
        }
    };
    form.keep_busy(50);
    press(&mut work, TAB);
    press(&mut work, B);
    assert_eq!(form.texts(), ["", "b"]);

    // One click right behind another: the first field has the mouse until it reads the release.
    let [first, second] = [form.first, form.second].map(|field| work.middle(field));
    assert!(work.button(first, true));
    form.keep_busy(50);
    for ((x, y), down) in [(first, false), (second, true), (second, false)] {
        let button = 1;
        assert!(work.send_at_once(Event::Button { x, y, button, down }));
    }
    press(&mut work, C);
    assert_eq!(form.texts(), ["", "bc"]);
}

#[test]
fn a_button_comes_up_when_the_control_it_was_pressed_on_is_gone() {
    let form = Form::open();
    let mut work = Work::new(&form);
    let at = work.middle(form.first);
    assert!(work.button(at, true));
    form.ask(form.dialog, REPLACE, form.first, form.second as isize);
    assert!(work.button(at, false));
    work.chord(&[A]);
    assert_eq!(form.texts()[1], "a");
}

#[test]
fn quick_clicks_into_a_window_without_controls_never_wait() {
    let form = Form::open();
    let mut work = Work::new(&form);
    // Right of the button, where the form itself gets the mouse.
    let (x, y) = (280, 120);
    form.keep_busy(90);
    let began = Instant::now();
    for down in [true, false, true, false] {
        let button = 1;
        assert!(work.send_at_once(Event::Button { x, y, button, down }));
    }
    let took = began.elapsed();
    assert!(took < Duration::from_millis(70), "{took:?}");
}

#[test]
fn a_release_without_its_press_leaves_the_input_as_it_is() {
    let form = Form::open();
    let mut work = Work::new(&form);
    // Straight into the endpoint, as from a browser. The worker's route has its own test.
    let (x, y) = work.middle(form.second);
    let button = 1;
    for (code, lost) in [
        (
            A,
            Event::Key {
                code: A,
                down: false,
            },
        ),
        (
            SHIFT,
            Event::Key {
                code: SHIFT,
                down: false,
            },
        ),
        (
            B,
            Event::Button {
                x,
                y,
                button,
                down: false,
            },
        ),
    ] {
        assert_eq!(work.input.deliver(lost), Ok(true));
        work.chord(&[code]);
    }
    assert!(form.has_focus(form.first), "nothing was clicked");
    assert_eq!(form.texts(), ["ab", ""]);
}

#[test]
fn the_mouse_moves_first_and_then_clicks() {
    let form = Form::open();
    let mut work = Work::new(&form);
    work.chord(&[A]);
    let at = work.middle(form.second);
    for (x, y) in [work.middle(form.first), at] {
        assert!(work.send(Event::Move { x, y }));
        work.pointer = None;
    }
    assert!(work.button(at, true) && work.button(at, false));
    work.chord(&[B]);
    assert_eq!(form.texts(), ["a", "b"]);
}

#[test]
fn the_input_says_why_it_ended() {
    let form = Form::open();
    let mut work = Work::new(&form);
    let outside = Event::Move { x: 5000, y: 10 };
    assert_eq!(work.input.deliver(outside), Ok(false));
    assert_eq!(work.input.stopped_by(), Some(InputStop::PointerOutside));

    let mut work = Work::new(&form);
    let press = Event::Key {
        code: SHIFT,
        down: true,
    };
    assert_eq!(work.input.deliver(press), Ok(true));
    let _other = Form::open();
    assert_eq!(work.input.recheck_input(), Ok(false));
    assert_eq!(work.input.stopped_by(), Some(InputStop::NotInFront));
}
