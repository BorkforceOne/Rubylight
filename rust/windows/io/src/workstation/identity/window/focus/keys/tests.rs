//! Types into a real text field in another thread, as Work does into a program's window.

use super::*;
use std::sync::mpsc;
use windows::{
    Win32::{
        Foundation::{HWND, LRESULT},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::EM_GETSEL,
            Input::KeyboardAndMouse::{
                ACTIVATE_KEYBOARD_LAYOUT_FLAGS, ActivateKeyboardLayout, GetAsyncKeyState, GetFocus,
                GetKeyState, GetKeyboardLayoutList, LoadKeyboardLayoutW, SetFocus,
                UnloadKeyboardLayout,
            },
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

const A: u16 = 0x04;
const C: u16 = 0x06;
const E: u16 = 0x08;
const F: u16 = 0x09;
const Q: u16 = 0x14;
const W: u16 = 0x1a;
const ONE: u16 = 0x1e;
const TWO: u16 = 0x1f;
/// The key right of ß, a dead acute accent on a German keyboard.
const ACCENT: u16 = 0x2e;
const END: u16 = 0x4d;
const HOME: u16 = 0x4a;
const LEFT: u16 = 0x50;
const CTRL: u16 = 0xe0;
const SHIFT: u16 = 0xe1;
const ALT: u16 = 0xe2;
const ALT_GR: u16 = 0xe6;

const HELD: u32 = WM_APP;
const HANG: u32 = WM_APP + 1;
const FOCUS: u32 = WM_APP + 2;

/// Shift, Ctrl and Alt as bits 0 to 2, as the calling thread is told.
fn told() -> isize {
    // SAFETY: only reads the state of three keys.
    let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(key.0)) } < 0;
    isize::from(down(VK_SHIFT))
        | isize::from(down(VK_CONTROL)) << 1
        | isize::from(down(VK_MENU)) << 2
}

/// What the program saw: message, key or character, and what it was told is held.
type Seen = (u32, usize, isize);

struct Program {
    window: usize,
    field: usize,
    thread: u32,
    seen: mpsc::Receiver<Seen>,
    running: Option<std::thread::JoinHandle<()>>,
}

unsafe extern "system" fn answer(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        HELD => LRESULT(told()),
        // SAFETY: only reads which window of this thread has the focus.
        FOCUS => LRESULT(unsafe { GetFocus() }.0 as isize),
        // SAFETY: the parameters of this very call, passed on.
        _ => unsafe { DefWindowProcW(window, message, w, l) },
    }
}

impl Program {
    /// A window with a text field in a thread of its own, with this keyboard layout. It needs
    /// `pause` for each message.
    fn new(layout: PCWSTR, text: &str, pause: Duration) -> Self {
        Self::with_frames(layout, text, pause, Duration::ZERO)
    }

    /// One that reads all there is and then draws for `frame`, as games do.
    fn with_frames(layout: PCWSTR, text: &str, pause: Duration, frame: Duration) -> Self {
        let (ready, opened) = mpsc::channel();
        let (saw, seen) = mpsc::channel();
        let (layout, text) = (layout.0 as usize, HSTRING::from(text));
        let running = std::thread::spawn(move || {
            // SAFETY: windows, layout and messages of this thread alone, all with live locals.
            unsafe {
                let mut known = [HKL::default(); 64];
                let count = GetKeyboardLayoutList(Some(&mut known)) as usize;
                let none = ACTIVATE_KEYBOARD_LAYOUT_FLAGS(0);
                let layout = LoadKeyboardLayoutW(PCWSTR(layout as *const u16), none).unwrap();
                ActivateKeyboardLayout(layout, none).unwrap();
                let instance = GetModuleHandleW(None).unwrap().into();
                let name = w!("RubylightKeyTest");
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(answer),
                    hInstance: instance,
                    lpszClassName: name,
                    ..Default::default()
                });
                let make = |class, text: &HSTRING, style, parent| {
                    let ex = WS_EX_NOACTIVATE;
                    let (parent, instance) = (parent, Some(instance));
                    CreateWindowExW(
                        ex, class, text, style, 0, 0, 200, 40, parent, None, instance, None,
                    )
                    .unwrap()
                };
                let window = make(name, &HSTRING::new(), WS_POPUP, None);
                let field = make(w!("EDIT"), &text, WS_CHILD | WS_VISIBLE, Some(window));
                let _ = SetFocus(Some(field));
                ready
                    .send((window.0 as usize, field.0 as usize, GetCurrentThreadId()))
                    .unwrap();
                let mut message = MSG::default();
                loop {
                    if frame.is_zero() {
                        if !GetMessageW(&mut message, None, 0, 0).as_bool() {
                            break;
                        }
                    } else if !PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                        std::thread::sleep(frame);
                        continue;
                    } else if message.message == WM_QUIT {
                        break;
                    }
                    std::thread::sleep(pause);
                    let (kind, value) = (message.message, message.wParam.0);
                    if kind == HANG {
                        std::thread::sleep(Duration::from_millis(value as u64));
                        continue;
                    }
                    if (WM_KEYFIRST..=WM_KEYLAST).contains(&kind) || kind == WM_LBUTTONDOWN {
                        saw.send((kind, value, told())).unwrap();
                    }
                    // Ctrl+C and Ctrl+V would reach this PC's own clipboard.
                    let button = [WM_LBUTTONDOWN, WM_LBUTTONUP].contains(&kind);
                    if kind == WM_CHAR && value < 0x20 || button {
                        continue;
                    }
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
                if !known[..count].contains(&layout) {
                    let _ = UnloadKeyboardLayout(layout);
                }
            }
        });
        let (window, field, thread) = opened.recv().unwrap();
        Self {
            window,
            field,
            thread,
            seen,
            running: Some(running),
        }
    }

    /// Every message before this one is handled, then this thread's answer.
    fn ask(&self, window: usize, message: u32, w: usize, l: isize) -> isize {
        self.settle();
        // SAFETY: a message with valid parameters to this test's own window.
        unsafe { SendMessageW(hwnd_of(window), message, Some(WPARAM(w)), Some(LPARAM(l))) }.0
    }

    fn settle(&self) {
        // SAFETY: only looks whether messages of this test's own thread are left.
        let left = || unsafe {
            let mut result = 0;
            SendMessageTimeoutW(
                hwnd_of(self.window),
                WM_NULL,
                WPARAM(0),
                LPARAM(0),
                SMTO_NORMAL,
                5000,
                Some(&mut result),
            )
            .0
        };
        // More turns than any test here posts messages.
        for _ in 0..60 {
            assert_ne!(left(), 0, "the program hangs");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn text(&self) -> String {
        self.settle();
        let mut text = [0; 64];
        let (size, to) = (text.len(), text.as_mut_ptr() as isize);
        let length = self.ask(self.field, WM_GETTEXT, size, to);
        String::from_utf16_lossy(&text[..length as usize])
    }

    fn selection(&self) -> (isize, isize) {
        let packed = self.ask(self.field, EM_GETSEL, 0, 0);
        (packed & 0xffff, packed >> 16 & 0xffff)
    }

    /// What it is told is held, asked outside of any key.
    fn held(&self) -> isize {
        self.ask(self.window, HELD, 0, 0)
    }

    fn post(&self, message: Message) {
        let Message(message, w, l) = message;
        // SAFETY: a key or button message to this test's own window.
        unsafe { PostMessageW(Some(hwnd_of(self.field)), message, WPARAM(w), LPARAM(l)) }.unwrap();
    }

    /// It reads nothing for this long, from now on.
    fn hang(&self, milliseconds: usize) {
        self.settle();
        self.post(Message(HANG, milliseconds, 0));
        std::thread::sleep(Duration::from_millis(5));
    }

    fn close(&mut self) {
        // SAFETY: ends the message loop of this test's own thread.
        unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) }.unwrap();
        self.running.take().unwrap().join().unwrap();
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        // Also after a failure: it takes back the layout that it loaded into the session.
        if let Some(running) = self.running.take() {
            // SAFETY: ends the message loop of this test's own thread.
            let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
            let _ = running.join();
        }
    }
}

/// Keys and the left button as `WindowInput` sends them.
#[derive(Default)]
struct Typist {
    shared: SharedKeys,
    down: Vec<u16>,
}

impl Typist {
    fn key(&mut self, program: &Program, code: u16, down: bool) {
        let control = Control::Key(code);
        if (self.shared).swallows(control, down, self.down.contains(&code)) {
            return;
        }
        let now = Modifiers::of(self.down.iter().copied()).after(code, down);
        let message = key(code, down, false, now, program.thread).unwrap();
        if !self.shared.show(program.field, program.thread, now) {
            self.shared.mute(control);
            return;
        }
        self.down.retain(|&held| held != code);
        if down {
            self.down.push(code);
        }
        let kind = message.0;
        program.post(message);
        self.shared.posted(kind);
    }

    fn click(&mut self, program: &Program) {
        for (down, message) in [(true, WM_LBUTTONDOWN), (false, WM_LBUTTONUP)] {
            if !self.shared.swallows(Control::Button(1), down, !down) {
                self.shared.aim(program.field, program.thread);
                program.post(Message(message, 9, 0));
                self.shared.posted(message);
            }
        }
    }

    /// The same, and the program has read each key before the next one. A character goes behind
    /// the keys that already wait.
    fn slow_chord(&mut self, program: &Program, codes: &[u16]) {
        let up = codes.iter().rev().map(|&code| (code, false));
        for (code, down) in codes.iter().map(|&code| (code, true)).chain(up) {
            self.key(program, code, down);
            program.settle();
        }
    }

    /// As when Work ends or the device goes.
    fn let_go(&mut self) {
        self.shared.let_go();
        self.shared.unmute_all();
        self.down.clear();
    }

    /// All of them down in this order, then up again.
    fn chord(&mut self, program: &Program, codes: &[u16]) {
        for &code in codes {
            self.key(program, code, true);
        }
        for &code in codes.iter().rev() {
            self.key(program, code, false);
        }
    }
}

const US: PCWSTR = w!("00000409");
const GERMAN: PCWSTR = w!("00000407");
const NO_PAUSE: Duration = Duration::ZERO;

#[test]
fn a_held_shift_or_alt_gr_types_its_characters() {
    let (program, mut typist) = (Program::new(US, "", NO_PAUSE), Typist::default());
    for codes in [
        &[A][..],
        &[SHIFT, A, C, E],
        &[SHIFT, ONE],
        &[SHIFT, TWO],
        &[A],
    ] {
        typist.chord(&program, codes);
    }
    assert_eq!(program.text(), "aACE!@a");
    assert_eq!(program.held(), 0);
    // Nobody lets go of Shift in between.
    typist.key(&program, SHIFT, true);
    for code in [A, C, E] {
        typist.chord(&program, &[code]);
    }
    typist.key(&program, SHIFT, false);
    assert_eq!(program.text(), "aACE!@aACE");

    let (program, mut typist) = (Program::new(GERMAN, "", NO_PAUSE), Typist::default());
    for codes in [
        &[ALT_GR, Q][..],
        &[ACCENT],
        &[E],
        &[SHIFT, ACCENT],
        &[E],
        &[Q],
    ] {
        typist.chord(&program, codes);
    }
    assert_eq!(program.text(), "@éèq");
    assert_eq!(program.held(), 0);
}

#[test]
fn the_numeric_pad_types_digits() {
    let (program, mut typist) = (Program::new(US, "", NO_PAUSE), Typist::default());
    // 1 to 9, 0, the point, then the arrows beside the letters.
    for code in 0x59..=0x63 {
        typist.chord(&program, &[code]);
    }
    program.settle();
    typist.slow_chord(&program, &[LEFT]);
    typist.chord(&program, &[A]);
    assert_eq!(program.text(), "1234567890a.");
}

#[test]
fn shortcuts_reach_the_program_as_shortcuts() {
    let (program, mut typist) = (Program::new(US, "one two", NO_PAUSE), Typist::default());
    typist.chord(&program, &[SHIFT, END]);
    assert_eq!(program.selection(), (0, 7));
    typist.chord(&program, &[END]);
    typist.chord(&program, &[CTRL, SHIFT, LEFT]);
    assert_eq!(program.selection(), (4, 7));
    typist.chord(&program, &[HOME]);
    assert_eq!(program.selection(), (0, 0));

    program.seen.try_iter().for_each(drop);
    typist.slow_chord(&program, &[CTRL, C]);
    typist.slow_chord(&program, &[ALT, F]);
    typist.slow_chord(&program, &[ALT_GR, F]);
    // The mouse with Ctrl, which marks one file more.
    typist.key(&program, CTRL, true);
    typist.click(&program);
    typist.key(&program, CTRL, false);
    program.settle();
    let seen: Vec<_> = program.seen.try_iter().collect();
    let (ctrl, alt) = (0x11, 0x12);
    assert_eq!(
        seen,
        [
            (WM_KEYDOWN, ctrl, 2),
            (WM_KEYDOWN, 0x43, 2),
            (WM_CHAR, 3, 2),
            (WM_KEYUP, 0x43, 2),
            (WM_KEYUP, ctrl, 0),
            (WM_SYSKEYDOWN, alt, 4),
            (WM_SYSKEYDOWN, 0x46, 4),
            (WM_SYSCHAR, 0x66, 4),
            (WM_SYSKEYUP, 0x46, 4),
            (WM_KEYUP, alt, 0),
            // A US keyboard has no AltGr, so the right Alt key is Alt.
            (WM_SYSKEYDOWN, alt, 4),
            (WM_SYSKEYDOWN, 0x46, 4),
            (WM_SYSCHAR, 0x66, 4),
            (WM_SYSKEYUP, 0x46, 4),
            (WM_KEYUP, alt, 0),
            (WM_KEYDOWN, ctrl, 2),
            (WM_LBUTTONDOWN, 9, 2),
            (WM_KEYUP, ctrl, 0),
        ]
    );
    assert_eq!(program.text(), "one two");
}

#[test]
fn fast_typing_into_a_slow_program_keeps_every_shift() {
    let program = Program::new(US, "", Duration::from_millis(3));
    let mut typist = Typist::default();
    for _ in 0..4 {
        typist.chord(&program, &[SHIFT, A]);
        typist.chord(&program, &[C]);
    }
    assert_eq!(program.text(), "AcAcAcAc");
    // One that is busy for a moment reads the letter while Shift is still shown.
    typist.key(&program, SHIFT, true);
    program.hang(70);
    typist.chord(&program, &[A]);
    typist.key(&program, SHIFT, false);
    assert_eq!(program.text(), "AcAcAcAcA");
}

#[test]
fn a_program_that_reads_once_a_frame_gets_its_shortcuts() {
    // One tick of Windows' clock, so about 16 ms.
    let frame = Duration::from_millis(10);
    let program = Program::with_frames(US, "", NO_PAUSE, frame);
    let mut typist = Typist::default();
    typist.chord(&program, &[A]);
    for _ in 0..20 {
        program.post(Message(WM_MOUSEMOVE, 0, 0));
        typist.shared.posted(WM_MOUSEMOVE);
    }
    // The mouse rested for a moment. A letter right before the shortcut doesn't make its moves new.
    std::thread::sleep(READ_LIMIT + Duration::from_millis(20));
    typist.chord(&program, &[C]);
    typist.chord(&program, &[CTRL, C]);
    assert!(typist.shared.muted.is_empty());
    assert_eq!(characters(&program), [0x61, 0x63, 3]);
}

#[test]
fn letters_that_a_slow_program_still_has_to_read_get_no_ctrl() {
    let program = Program::new(US, "", Duration::from_millis(15));
    let mut typist = Typist::default();
    for code in [A, C, W] {
        typist.chord(&program, &[code]);
    }
    // It answers all along, but reads only one of them each time.
    typist.chord(&program, &[CTRL, C]);
    program.settle();
    let first: Vec<_> = (program.seen.try_iter())
        .filter(|seen| seen.0 == WM_KEYDOWN)
        .take(3)
        .collect();
    assert_eq!(first, [0x41, 0x43, 0x57].map(|key| (WM_KEYDOWN, key, 0)));
}

/// `WM_CHAR` for each character that the program was given.
fn characters(program: &Program) -> Vec<usize> {
    program.settle();
    (program.seen.try_iter())
        .filter(|seen| seen.0 == WM_CHAR)
        .map(|seen| seen.1)
        .collect()
}

#[test]
fn a_letter_that_waits_never_becomes_a_shortcut() {
    let (program, mut typist) = (Program::new(US, "", NO_PAUSE), Typist::default());
    typist.chord(&program, &[A]);
    program.hang(300);
    // Ctrl would reach the waiting W, so it's left out, and so is what is pressed with it.
    typist.chord(&program, &[W]);
    typist.key(&program, CTRL, true);
    typist.key(&program, C, true);
    typist.click(&program);
    typist.key(&program, CTRL, false);
    typist.key(&program, C, false);
    assert_eq!(characters(&program), [0x61, 0x77]);
    // Only until it's up again.
    typist.chord(&program, &[CTRL, C]);
    typist.chord(&program, &[A]);
    assert_eq!(characters(&program), [3, 0x61]);

    // A program that is busy when Ctrl+C comes and goes never gets a "c".
    program.hang(300);
    typist.chord(&program, &[CTRL, C]);
    typist.chord(&program, &[ALT_GR, C]);
    assert_eq!(characters(&program), [0; 0]);

    // One that needs a moment gets the letter first and the shortcut after it.
    program.hang(50);
    typist.chord(&program, &[W]);
    typist.chord(&program, &[CTRL, C]);
    assert_eq!(characters(&program), [0x77, 3]);

    // The same with a click instead of a letter: it stays a click without Ctrl.
    program.hang(50);
    typist.click(&program);
    typist.chord(&program, &[CTRL, C]);
    program.settle();
    let seen: Vec<_> = program.seen.try_iter().collect();
    assert!(seen.contains(&(WM_LBUTTONDOWN, 9, 0)) && seen.contains(&(WM_CHAR, 3, 2)));

    // Letting go waits as well: C is read as Ctrl+C.
    typist.key(&program, CTRL, true);
    program.hang(20);
    typist.key(&program, C, true);
    typist.let_go();
    assert_eq!(characters(&program), [3]);
    assert_eq!(program.held(), 0);
}

#[test]
fn a_key_that_is_already_down_comes_up_after_a_ctrl_that_was_left_out() {
    let (program, mut typist) = (Program::new(US, "", NO_PAUSE), Typist::default());
    typist.key(&program, A, true);
    typist.shared.mute(Control::Key(CTRL));
    typist.key(&program, C, true);
    typist.key(&program, A, false);
    typist.key(&program, CTRL, false);
    typist.key(&program, C, false);
    assert!(typist.shared.muted.is_empty() && typist.down.is_empty());
    assert_eq!(characters(&program), [0x61]);
}

#[test]
fn nothing_stays_held_however_it_ends() {
    let program = Program::new(US, "", NO_PAUSE);
    let other = Program::new(US, "", NO_PAUSE);
    let focus = program.ask(program.window, FOCUS, 0, 0);
    assert_eq!(focus, program.field as isize);
    // Focus gone, control passed on, connection lost, Work ended or an error in between.
    let ends: [&dyn Fn(&mut Typist); 3] = [
        &|typist| typist.let_go(),
        &|typist| *typist = Typist::default(),
        &|typist| typist.shared.aim(other.field, other.thread),
    ];
    for end in ends {
        let mut typist = Typist::default();
        for code in [CTRL, SHIFT, ALT] {
            typist.key(&program, code, true);
        }
        // Types nothing in any layout. With these three held, C is a character in some.
        typist.key(&program, END, true);
        assert_eq!((program.held(), told()), (7, 7));
        // SAFETY: only reads the state of one key.
        let hardware = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) } < 0;
        assert!(!hardware, "no real key is down in the session");
        end(&mut typist);
        assert_eq!((program.held(), other.held(), told()), (0, 0, 0));
        assert!(typist.shared.joined.is_none());
        assert_eq!(program.ask(program.window, FOCUS, 0, 0), focus);
    }

    // The window closes with Ctrl held. The next one gets its keys as ever.
    let (mut closing, mut typist) = (Program::new(US, "", NO_PAUSE), Typist::default());
    typist.key(&closing, CTRL, true);
    closing.close();
    typist.let_go();
    assert_eq!((program.held(), told()), (0, 0));
    typist.chord(&program, &[SHIFT, A]);
    assert_eq!(program.text(), "A");
}

#[test]
fn a_worker_that_ended_with_ctrl_held_leaves_nothing_behind() {
    let program = Program::new(US, "", NO_PAUSE);
    let (window, thread) = (program.field, program.thread);
    let worker = std::thread::spawn(move || {
        let mut keys = SharedKeys::default();
        assert!(keys.show(window, thread, Modifiers::of([CTRL])) && keys.joined.is_some());
        // Nobody parts the threads, as when the process is killed.
        std::mem::forget(keys.joined.take());
    });
    worker.join().unwrap();
    let mut typist = Typist::default();
    typist.chord(&program, &[A]);
    assert_eq!((program.text().as_str(), program.held()), ("a", 0));
}

#[test]
fn a_window_that_cannot_share_its_keys_still_gets_them() {
    // A thread is never joined with itself, so this stands for a console's window.
    // SAFETY: only reads this thread's ID.
    let own = unsafe { GetCurrentThreadId() };
    assert!(Joined::new(own).is_err());
    let mut keys = SharedKeys::default();
    let shift = Modifiers::of([SHIFT]);
    assert!(keys.show(0, own, shift) && keys.joined.is_none());
    assert!(keys.show(0, own, Modifiers::default()));
    assert_eq!(told(), 0);
}

#[test]
fn a_program_that_hangs_holds_nobody_up() {
    let (program, mut typist) = (Program::new(US, "", NO_PAUSE), Typist::default());
    program.hang(1500);
    let began = Instant::now();
    typist.chord(&program, &[CTRL, C]);
    typist.chord(&program, &[SHIFT, A]);
    typist.let_go();
    let took = began.elapsed();
    assert!(took < Duration::from_millis(600), "{took:?}");
    assert_eq!((program.held(), told()), (0, 0));
}
