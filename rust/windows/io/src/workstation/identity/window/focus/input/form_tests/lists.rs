//! Opens the lists of real drop-down fields, by click and by key, in the picture of the window
//! and on the full desktop.

use super::*;
use windows::Win32::{
    System::{
        ApplicationInstallationAndServicing::{
            ACTCTXW, ActivateActCtx, CreateActCtxW, DeactivateActCtx,
        },
        WindowsProgramming::ACTCTX_FLAG_RESOURCE_NAME_VALID,
    },
    UI::Controls::{CB_SETMINVISIBLE, COMBOBOXINFO, GetComboBoxInfo},
};

const G: u16 = 0x0a;
const ESCAPE: u16 = 0x29;
const DOWN: u16 = 0x51;
const CHOICES: [&str; 3] = ["Alpha", "Beta", "Gamma"];

/// Both kinds of field, as plain programs and as programs with the look of today have them.
/// Windows keeps two separate makings of the same field for that.
const KINDS: [(i32, bool); 4] = [
    (CBS_DROPDOWNLIST, false),
    (CBS_DROPDOWNLIST, true),
    (CBS_DROPDOWN, false),
    (CBS_DROPDOWN, true),
];

/// The same with every kind. The next form opens before the last one closes: Windows lets only the
/// program in front bring another window there.
fn with_each_kind(test: impl Fn((i32, bool), &Lists)) {
    let mut last: Option<Lists> = None;
    for kind in KINDS {
        let lists = Lists::open(kind);
        drop(last);
        test(kind, &lists);
        last = Some(lists);
    }
}

/// From here on no field has named its list yet.
fn forget() {
    *dropdown::last_named() = None;
}

/// Controls that a thread makes meanwhile have the look of today.
struct Themed(usize);

impl Themed {
    fn new() -> Self {
        // This file carries the manifest that programs otherwise bring along.
        let windows = std::env::var("SystemRoot").unwrap();
        let source = HSTRING::from(format!(r"{windows}\System32\shell32.dll"));
        let context = ACTCTXW {
            cbSize: size_of::<ACTCTXW>() as u32,
            dwFlags: ACTCTX_FLAG_RESOURCE_NAME_VALID,
            lpSource: PCWSTR(source.as_ptr()),
            lpResourceName: PCWSTR(124 as *const u16),
            ..Default::default()
        };
        let mut cookie = 0;
        // SAFETY: a complete live description, and a live local for the cookie.
        unsafe {
            let context = CreateActCtxW(&context).unwrap();
            ActivateActCtx(Some(context), &mut cookie).unwrap();
        }
        Self(cookie)
    }
}

impl Drop for Themed {
    fn drop(&mut self) {
        // SAFETY: the cookie of this very thread's last activation.
        let _ = unsafe { DeactivateActCtx(0, self.0) };
    }
}

/// A form with a drop-down field and, right below, a field that the open list covers.
struct Lists {
    form: Form,
    field: usize,
    list: usize,
    covered: usize,
    /// A window of the same thread and the same class as the list, but nobody's list.
    stranger: usize,
}

impl Lists {
    fn open((style, themed): (i32, bool)) -> Self {
        let (says, hears) = mpsc::channel();
        let form = Form::open_with(move |dialog| {
            let make = |class, ex, style, [x, y, width, height]: [i32; 4], of| {
                // SAFETY: a window of the form's own thread, with live parameters.
                unsafe {
                    CreateWindowExW(
                        ex, class, None, style, x, y, width, height, of, None, None, None,
                    )
                }
                .unwrap()
            };
            let theme = themed.then(Themed::new);
            let within = WS_CHILD | WS_VISIBLE | WS_TABSTOP;
            let drops = within | WS_VSCROLL | WINDOW_STYLE(style as u32);
            let place = [220, 60, 80, 120];
            let field = make(
                w!("COMBOBOX"),
                Default::default(),
                drops,
                place,
                Some(dialog),
            );
            drop(theme);
            for choice in CHOICES {
                let choice = HSTRING::from(choice);
                // SAFETY: a live text for the field that this thread has just made.
                unsafe {
                    let text = LPARAM(choice.as_ptr() as isize);
                    SendMessageW(field, CB_ADDSTRING, None, Some(text));
                }
            }
            let place = [220, 100, 80, 24];
            let covered = make(
                w!("EDIT"),
                Default::default(),
                within | WS_BORDER,
                place,
                Some(dialog),
            );
            let stranger = make(
                w!("ComboLBox"),
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                WS_POPUP | WS_VISIBLE | WS_BORDER,
                [600, 80, 60, 60],
                None,
            );
            says.send([field, covered, stranger].map(|w| w.0 as usize))
                .unwrap();
        });
        let [field, covered, stranger] = hears.recv().unwrap();
        let mut info = COMBOBOXINFO {
            cbSize: size_of::<COMBOBOXINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: fills a live local about this test's own field.
        unsafe { GetComboBoxInfo(hwnd_of(field), &mut info) }.unwrap();
        Self {
            form,
            field,
            list: info.hwndList.0 as usize,
            covered,
            stranger,
        }
    }

    /// More lines than the list shows at once, so it has a scroll bar.
    fn fill(&self) {
        for line in 0..30 {
            let text = HSTRING::from(format!("Line {line}"));
            let text = text.as_ptr() as isize;
            self.form.ask(self.field, CB_ADDSTRING, 0, text);
        }
        // With the look of today it would otherwise be as long as the screen allows.
        self.form.ask(self.field, CB_SETMINVISIBLE, 4, 0);
    }

    /// The lower arrow of the list's scroll bar.
    fn scroll_arrow(&self, work: &Work) -> (u32, u32) {
        let mut area = RECT::default();
        // SAFETY: fills a live local with the place of this test's own window.
        unsafe { GetWindowRect(hwnd_of(self.list), &mut area) }.unwrap();
        let (left, top) = work.window.client_origin();
        (
            (area.right - left - 9) as u32,
            (area.bottom - top - 9) as u32,
        )
    }

    /// The first line that the list shows.
    fn first_shown(&self) -> isize {
        self.form.ask(self.list, LB_GETTOPINDEX, 0, 0)
    }

    fn is_open(&self) -> bool {
        std::thread::sleep(PAUSE);
        self.form.ask(self.field, CB_GETDROPPEDSTATE, 0, 0) != 0
    }

    /// What has the keyboard and what has the mouse. The program isn't asked for it.
    fn holders(&self) -> [usize; 2] {
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: reads which windows of this test's own thread have what, into a live local.
        unsafe {
            let thread = GetWindowThreadProcessId(hwnd_of(self.form.dialog), None);
            GetGUIThreadInfo(thread, &mut info).unwrap();
        }
        [info.hwndFocus, info.hwndCapture].map(|window| window.0 as usize)
    }

    fn has_mouse(&self) -> usize {
        self.holders()[1]
    }

    /// The list is open, and Windows has given it the mouse. That is what used to end the input.
    /// On most PCs it slides open before, and its field has the mouse for a moment.
    #[track_caller]
    fn is_open_with_the_mouse(&self) {
        self.wait_until("the list has the mouse", || self.has_mouse() == self.list);
        assert!(self.is_open());
    }

    #[track_caller]
    fn wait_until(&self, what: &str, done: impl Fn() -> bool) {
        let began = Instant::now();
        while !done() {
            assert!(began.elapsed() < Duration::from_secs(5), "never: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn choice(&self) -> String {
        self.form.text(self.field)
    }

    /// The line that is marked in the list, as Enter would take it.
    fn marked(&self) -> isize {
        self.form.ask(self.list, LB_GETCURSEL, 0, 0)
    }

    /// The arrow at the right end of the field.
    fn arrow(&self, work: &Work) -> (u32, u32) {
        let (x, y) = work.middle(self.field);
        (x + 30, y)
    }

    /// The middle of a line in the open list.
    fn line(&self, work: &Work, line: usize) -> (u32, u32) {
        let mut area = RECT::default();
        self.form
            .ask(self.list, LB_GETITEMRECT, line, &raw mut area as isize);
        let mut at = POINT {
            x: (area.left + area.right) / 2,
            y: (area.top + area.bottom) / 2,
        };
        // SAFETY: turns a live local into a point of the screen.
        unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(hwnd_of(self.list), &mut at) }
            .unwrap();
        let (left, top) = work.window.client_origin();
        ((at.x - left) as u32, (at.y - top) as u32)
    }

    /// The list is there, and nobody has the mouse: as while it slides open, but it stays so. A list
    /// that is really open would close without the mouse.
    #[track_caller]
    fn is_there_without_the_mouse(&self) {
        self.form.ask(self.form.dialog, CAPTURE, 0, 0);
        // SAFETY: shows this test's own window where it was open last.
        let _ = unsafe { ShowWindow(hwnd_of(self.list), SW_SHOWNA) };
        assert_eq!(self.has_mouse(), 0);
    }

    /// Put the list away again, whether its field knows that it was there or not.
    fn hide(&self) {
        self.form.ask(self.field, CB_SHOWDROPDOWN, 0, 0);
        // SAFETY: hides this test's own window.
        let _ = unsafe { ShowWindow(hwnd_of(self.list), SW_HIDE) };
    }

    /// Whether an event may go to this window as the open list of the field with the keyboard.
    fn counts_as_open(&self, work: &Work, window: usize) -> bool {
        let window = observe_window_metadata(window).unwrap();
        work.window.has_open_list(&window).unwrap()
    }

    /// Whether the open list lies over this point of the form.
    fn covers(&self, work: &Work, (x, y): (u32, u32)) -> bool {
        let (left, top) = work.window.client_origin();
        let (x, y) = (x as i32 + left, y as i32 + top);
        // SAFETY: only asks which window is at a point.
        unsafe { WindowFromPhysicalPoint(POINT { x, y }) }.0 as usize == self.list
    }

    /// The field moves down until only the first line of its open list lies within the form.
    fn hang_over_the_edge(&self, work: &Work) {
        let mut place = RECT::default();
        // SAFETY: fills a live local with the place of this test's own window.
        unsafe { GetWindowRect(hwnd_of(self.field), &mut place) }.unwrap();
        let line = self.form.ask(self.list, LB_GETITEMHEIGHT, 0, 0) as i32;
        let y = work.window.size().1 as i32 - (place.bottom - place.top) - line - 2;
        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
        // SAFETY: moves this test's own window.
        unsafe { SetWindowPos(hwnd_of(self.field), None, 220, y, 0, 0, flags) }.unwrap();
    }
}

#[test]
fn an_open_list_takes_the_keys_and_its_field_shows_the_choice() {
    with_each_kind(|kind, lists| {
        let mut work = Work::new(&lists.form);
        let arrow = lists.arrow(&work);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        for choice in &CHOICES[..2] {
            work.chord(&[DOWN]);
            assert_eq!(&lists.choice(), choice);
        }
        // A device that asks for the input only now gets it.
        work.input.release().unwrap();
        let mut work = Work::new(&lists.form);
        work.window.check_input_target().unwrap();
        lists.is_open_with_the_mouse();
        if kind.0 == CBS_DROPDOWNLIST {
            work.chord(&[SHIFT, G]);
            assert_eq!(lists.choice(), "Gamma");
            work.chord(&[B]);
        }
        lists.is_open_with_the_mouse();
        // Enter takes the choice. It doesn't answer the form.
        work.chord(&[ENTER]);
        assert!(!lists.is_open() && lists.form.exists());
        assert_eq!(lists.choice(), "Beta");

        // The same without the mouse, and Tab instead of Enter.
        work.chord(&[ALT, DOWN]);
        lists.is_open_with_the_mouse();
        work.chord(&[DOWN]);
        assert_eq!(lists.choice(), "Gamma");
        work.chord(&[TAB]);
        assert!(!lists.is_open());
        assert!(lists.form.has_focus(lists.covered));
        work.chord(&[A]);
        assert_eq!(lists.form.text(lists.covered), "a");
        assert_eq!(lists.choice(), "Gamma");
    });
}

#[test]
fn a_look_while_the_keyboard_leaves_the_list_ends_nothing() {
    with_each_kind(|_, lists| {
        let mut work = Work::new(&lists.form);
        let arrow = lists.arrow(&work);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let [down, up] = [true, false].map(|down| Event::Key { code: SHIFT, down });
        assert!(work.send(down));
        let (form, next) = (hwnd_of(lists.form.dialog), WPARAM(lists.covered));
        // SAFETY: a message to this test's own window, with two more of its windows.
        unsafe { PostMessageW(Some(form), LEAVE, next, LPARAM(lists.list as isize)) }.unwrap();
        lists.wait_until("the keyboard has left, the mouse not yet", || {
            lists.holders() == [lists.covered, lists.list]
        });
        assert!(work.pinned(None));
        assert_eq!(work.input.recheck_input(), Ok(true));
        assert!(work.send(up));
        work.chord(&[A]);
        assert_eq!(lists.form.text(lists.covered), "a");
    });
}

#[test]
fn beside_an_open_list_that_nobody_sees_the_mouse_works_on_what_the_picture_shows() {
    with_each_kind(|_, lists| {
        let mut work = Work::new(&lists.form);
        let arrow = lists.arrow(&work);
        work.click(arrow);
        work.chord(&[DOWN]);
        lists.is_open_with_the_mouse();
        let marked = lists.marked();

        // The pointer on its way over the list marks nothing there.
        let covered = work.middle(lists.covered);
        for (x, y) in [lists.line(&work, 2), covered] {
            assert!(lists.covers(&work, (x, y)));
            assert!(work.send(Event::Move { x, y }));
            work.pointer = None;
            lists.is_open_with_the_mouse();
            assert_eq!(lists.marked(), marked);
        }
        // A click there reaches the field in the picture and chooses nothing.
        work.click(covered);
        assert!(!lists.is_open());
        assert!(lists.form.has_focus(lists.covered));
        assert_eq!(lists.choice(), "Alpha");
        work.chord(&[A]);
        assert_eq!(lists.form.text(lists.covered), "a");

        // On the field itself a click opens and closes it, as in Windows.
        work.click(arrow);
        lists.is_open_with_the_mouse();
        work.click(arrow);
        assert!(!lists.is_open());
        assert!(work.stands());

        // Turning the wheel elsewhere closes it, too.
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let (x, y) = covered;
        let (dx, dy) = (0, -120);
        assert!(work.send(Event::Wheel { x, y, dx, dy }));
        assert!(!lists.is_open());
        assert_eq!(lists.choice(), "Alpha");
    });
}

#[test]
fn on_the_full_desktop_a_line_of_the_open_list_can_be_clicked() {
    with_each_kind(|_, lists| {
        let mut work = Work::on_the_desktop(&lists.form);
        let arrow = lists.arrow(&work);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let (x, y) = lists.line(&work, 1);
        assert!(lists.covers(&work, (x, y)));
        assert!(work.send(Event::Move { x, y }));
        work.pointer = None;
        assert_eq!(lists.marked(), 1, "the line under the pointer is marked");
        work.click((x, y));
        assert!(!lists.is_open());
        assert_eq!(lists.choice(), "Beta");

        // The form takes the next keys and clicks.
        work.chord(&[DOWN]);
        assert_eq!(lists.choice(), "Gamma");
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let first = work.middle(lists.form.first);
        work.click(first);
        assert!(!lists.is_open());
        work.chord(&[A]);
        assert_eq!(lists.form.texts()[0], "a");
        assert_eq!(lists.choice(), "Gamma");
    });
}

#[test]
fn on_the_full_desktop_the_scroll_bar_of_a_long_list_works() {
    with_each_kind(|_, lists| {
        lists.fill();
        let mut work = Work::on_the_desktop(&lists.form);
        let arrow = lists.arrow(&work);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let lower = lists.scroll_arrow(&work);
        work.click(lower);
        lists.is_open_with_the_mouse();
        assert_eq!(lists.form.ask(lists.list, LB_GETTOPINDEX, 0, 0), 1);
        let line = lists.line(&work, 2);
        work.click(line);
        assert!(!lists.is_open());
        assert_eq!(lists.choice(), "Gamma");
    });
}

#[test]
fn on_the_full_desktop_the_wheel_scrolls_an_open_list() {
    with_each_kind(|_, lists| {
        lists.fill();
        let mut work = Work::on_the_desktop(&lists.form);
        let arrow = lists.arrow(&work);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let (x, y) = lists.line(&work, 1);
        let dx = 0;
        for (dy, scrolled) in [(-120, true), (120, false)] {
            assert!(work.send(Event::Wheel { x, y, dx, dy }));
            lists.form.reads_all();
            assert_eq!(lists.first_shown() > 0, scrolled);
        }
        assert!(lists.is_open());
        lists.hide();
    });
}

/// While a button is down the list looks for the pointer itself, again and again.
#[test]
fn on_the_full_desktop_a_list_goes_on_scrolling_while_its_scroll_bar_is_held() {
    with_each_kind(|_, lists| {
        lists.fill();
        let mut work = Work::on_the_desktop(&lists.form);
        let arrow = lists.arrow(&work);
        // A click on the lower arrow is one line, and one right above it a page of four at most.
        for (above, click) in [(0, 1), (14, 4)] {
            work.click(arrow);
            lists.is_open_with_the_mouse();
            lists.form.ask(lists.list, LB_SETTOPINDEX, 0, 0);
            let (x, y) = lists.scroll_arrow(&work);
            let held = (x, y - above);
            assert!(work.button(held, true));
            std::thread::sleep(Duration::from_millis(900));
            assert!(work.button(held, false));
            let first = lists.first_shown();
            assert!(first > click + 1, "the first line shown is {first}");
            // It stays there, also now that the pointer is back above the list.
            std::thread::sleep(PAUSE);
            assert_eq!(lists.first_shown(), first);
            let line = lists.line(&work, first as usize + 1);
            work.click(line);
            let chosen = lists.form.ask(lists.field, CB_GETCURSEL, 0, 0);
            assert_eq!(chosen, first + 1);
        }
    });
}

#[test]
fn only_a_button_held_on_an_open_list_takes_the_pointer_along() {
    with_each_kind(|_, lists| {
        let rests = pointer();
        for on_the_desktop in [false, true] {
            let mut work = if on_the_desktop {
                Work::on_the_desktop(&lists.form)
            } else {
                Work::new(&lists.form)
            };
            let (left, top) = work.window.client_origin();
            let goes_to = |(x, y): (u32, u32)| {
                if on_the_desktop {
                    (x as i32 + left, y as i32 + top)
                } else {
                    // This picture doesn't show the list, so nobody can mean it.
                    rests
                }
            };
            // Not in a drag on the form, where Windows' own moves would end it.
            let (x, y) = work.middle(lists.form.first);
            assert!(work.button((x, y), true));
            assert!(work.send(Event::Move { x: x + 5, y }));
            assert_eq!(pointer(), rests, "full desktop {on_the_desktop}");
            assert!(work.button((x + 5, y), false));
            let arrow = lists.arrow(&work);
            work.click(arrow);
            lists.is_open_with_the_mouse();
            let [first, next] = [1, 2].map(|line| lists.line(&work, line));
            let (x, y) = first;
            assert!(work.send(Event::Move { x, y }));
            assert_eq!(pointer(), rests, "full desktop {on_the_desktop}");
            assert!(work.button(first, true));
            assert_eq!(pointer(), goes_to(first));
            let (x, y) = next;
            assert!(work.send(Event::Move { x, y }));
            assert_eq!(pointer(), goes_to(next));
            assert!(work.button(next, false));
            assert!(!lists.is_open());
            assert_eq!(pointer(), rests, "full desktop {on_the_desktop}");
        }
        // The input may also end while the button is down.
        let mut work = Work::on_the_desktop(&lists.form);
        let arrow = lists.arrow(&work);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let line = lists.line(&work, 1);
        assert!(work.button(line, true));
        assert_ne!(pointer(), rests);
        work.input.release().unwrap();
        assert_eq!(pointer(), rests);
        lists.hide();
    });
}

/// It would mark the line under the pointer if that still were where the last choice was.
#[test]
fn on_the_full_desktop_a_list_opens_again_with_its_own_line_marked() {
    with_each_kind(|_, lists| {
        let mut work = Work::on_the_desktop(&lists.form);
        let arrow = lists.arrow(&work);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let last = lists.line(&work, 2);
        work.click(last);
        assert!(!lists.is_open());
        assert_eq!(lists.choice(), "Gamma");
        lists.form.ask(lists.field, CB_SETCURSEL, 0, 0);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        std::thread::sleep(PAUSE);
        assert_eq!(lists.marked(), 0);
        work.chord(&[DOWN]);
        assert_eq!(lists.choice(), "Beta");
        lists.hide();
    });
}

#[test]
fn on_the_full_desktop_the_mouse_reaches_a_list_while_nobody_has_it() {
    with_each_kind(|_, lists| {
        let mut work = Work::on_the_desktop(&lists.form);
        let arrow = lists.arrow(&work);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let ((x, y), button) = (lists.line(&work, 1), 1);
        lists.hide();
        // First a list that has just been open, then one that nobody knows.
        for known in [true, false] {
            let [press, release] = [true, false].map(|down| Event::Button { x, y, button, down });
            for (what, event) in [
                ("move", Event::Move { x, y }),
                ("press", press),
                ("release", release),
            ] {
                if !known {
                    forget();
                }
                lists.is_there_without_the_mouse();
                assert!(lists.covers(&work, (x, y)));
                assert!(work.send_at_once(event), "{what}, known {known}");
            }
        }
        // Another window of the program still counts for nothing.
        lists.is_there_without_the_mouse();
        assert!(lists.counts_as_open(&work, lists.list));
        assert!(!lists.counts_as_open(&work, lists.stranger));
        lists.hide();
    });
}

#[test]
fn on_the_full_desktop_a_list_may_close_just_when_the_pointer_moves_over_it() {
    with_each_kind(|_, lists| {
        let mut work = Work::on_the_desktop(&lists.form);
        let arrow = lists.arrow(&work);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let (x, y) = lists.line(&work, 1);
        let field = hwnd_of(lists.field);
        BETWEEN_THE_LOOKS.set(Some(Box::new(move || {
            // SAFETY: a message without pointers to this test's own field.
            unsafe { SendMessageW(field, CB_SHOWDROPDOWN, Some(WPARAM(0)), None) };
        })));
        assert!(work.send(Event::Move { x, y }));
        assert!(!lists.is_open());
        work.chord(&[DOWN]);
        assert_eq!(lists.choice(), "Alpha");
    });
}

#[test]
fn on_the_full_desktop_the_button_can_stay_down_from_the_arrow_to_a_line() {
    with_each_kind(|(_, themed), lists| {
        let mut work = Work::on_the_desktop(&lists.form);
        let arrow = lists.arrow(&work);
        assert!(work.button(arrow, true));
        lists.wait_until("the list is there", || lists.is_open());
        let line = lists.line(&work, 2);
        for (x, y) in [(arrow.0, line.1), line] {
            assert!(work.send(Event::Move { x, y }));
        }
        assert!(work.button(line, false));
        // With the look of today the list stays open, and a click on the line chooses it.
        assert_eq!(lists.is_open(), themed);
        if themed {
            lists.is_open_with_the_mouse();
            work.click(line);
        }
        assert_eq!(lists.choice(), "Gamma");
    });
}

#[test]
fn a_field_that_has_named_its_list_is_not_asked_again() {
    with_each_kind(|_, lists| {
        let mut work = Work::on_the_desktop(&lists.form);
        let arrow = lists.arrow(&work);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let ((x, y), button) = (lists.line(&work, 1), 1);
        let on_the_line = Event::Move { x, y };
        assert!(work.send(on_the_line));
        // From here on the program says nothing for longer than anybody waits.
        lists.form.keep_busy(400);
        let began = Instant::now();
        // Another device asks for the input only now.
        work.input = work.window.private_input().unwrap().for_monitor((0, 0));
        let [press, release] = [true, false].map(|down| Event::Button { x, y, button, down });
        for (what, event) in [
            ("press", press),
            ("move", on_the_line),
            ("release", release),
        ] {
            assert!(work.send_at_once(event), "{what}");
            assert_eq!(work.input.recheck_input(), Ok(true));
        }
        let took = began.elapsed();
        assert!(took < Duration::from_millis(200), "asked again: {took:?}");
        lists.wait_until("the line is chosen", || !lists.is_open());
        assert_eq!(lists.choice(), "Beta");
    });
}

/// Only where it would go: a test never moves a real pen on somebody's PC.
#[test]
fn a_pen_meets_an_open_list_only_where_people_see_it() {
    with_each_kind(|_, lists| {
        let mut work = Work::new(&lists.form);
        let arrow = lists.arrow(&work);
        work.click(arrow);
        work.chord(&[DOWN]);
        lists.is_open_with_the_mouse();
        let (x, y) = work.middle(lists.covered);
        assert!(lists.covers(&work, (x, y)));
        let met = work.input.pen_place(x, y).unwrap().hit.unwrap();
        assert_eq!(met.handle, lists.covered);
        assert!(!lists.is_open());
        assert_eq!(lists.choice(), "Alpha");

        let mut work = Work::on_the_desktop(&lists.form);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let (x, y) = lists.line(&work, 1);
        let Event::Move { x, y } = work.in_the_picture(Event::Move { x, y }) else {
            unreachable!()
        };
        let met = work.input.pen_place(x, y).unwrap().hit.unwrap();
        assert_eq!(met.handle, lists.list);
        assert!(lists.is_open());
        lists.form.ask(lists.field, CB_SHOWDROPDOWN, 0, 0);
    });
}

#[test]
fn a_button_that_was_down_before_a_list_opened_comes_up_where_it_went_down() {
    with_each_kind(|_, lists| {
        let form = &lists.form;
        form.ask(form.dialog, WM_NEXTDLGCTL, lists.field, 1);
        let mut work = Work::new(form);
        // Below everything, where the form itself gets the mouse.
        let empty = (150, 140);
        assert!(work.button(empty, true));
        work.chord(&[ALT, DOWN]);
        lists.is_open_with_the_mouse();
        assert!(work.button(empty, false));
        lists.is_open_with_the_mouse();
        work.chord(&[DOWN]);
        assert_eq!(lists.choice(), "Alpha");
        form.ask(lists.field, CB_SHOWDROPDOWN, 0, 0);
    });
}

/// The part of a list that hangs over the edge of the form isn't the form's own area. Nobody may
/// take a place at the edge for the line that the pointer is really on.
#[test]
fn on_the_full_desktop_letting_go_beside_the_form_chooses_no_line() {
    with_each_kind(|_, lists| {
        let mut work = Work::on_the_desktop(&lists.form);
        lists.hang_over_the_edge(&work);
        let arrow = lists.arrow(&work);
        for from_the_arrow in [true, false] {
            let start = if from_the_arrow {
                arrow
            } else {
                work.click(arrow);
                lists.is_open_with_the_mouse();
                lists.line(&work, 0)
            };
            assert!(work.button(start, true));
            lists.wait_until("the list is there", || lists.is_open());
            let marked = lists.marked();
            let (x, y) = lists.line(&work, 2);
            assert!(y > work.window.size().1 && lists.covers(&work, (x, y)));
            assert!(work.send(Event::Move { x, y }));
            assert_eq!(lists.marked(), marked, "{from_the_arrow}");
            assert!(work.button((x, y), false));
            lists.form.ask(lists.field, CB_SHOWDROPDOWN, 0, 0);
            assert_eq!(lists.choice(), "", "{from_the_arrow}");
        }
        // The next line that somebody clicks is chosen as ever.
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let first = lists.line(&work, 0);
        work.click(first);
        assert!(!lists.is_open());
        assert_eq!(lists.choice(), "Alpha");
    });
}

#[test]
fn any_other_window_with_the_mouse_or_under_the_pointer_still_ends_the_input() {
    with_each_kind(|_, lists| {
        let form = &lists.form;
        let mut work = Work::new(form);
        let arrow = lists.arrow(&work);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        assert!(work.send(Event::Key {
            code: SHIFT,
            down: true
        }));
        // Same program, same thread, same class, and the field has the keyboard.
        form.ask(form.dialog, CAPTURE, lists.stranger, 0);
        assert_eq!(lists.has_mouse(), lists.stranger);
        assert_eq!(work.input.recheck_input(), Ok(false));
        assert_eq!(work.input.stopped_by(), Some(InputStop::PointerCovered));
        assert!(!work.stands());
        let refused = work.window.check_input_target().unwrap_err();
        assert_eq!(stop_of(&refused), Some(InputStop::PointerCovered));
        work.input.release().unwrap();

        // It lies over the form while the right list is open again.
        form.ask(form.dialog, CAPTURE, 0, 0);
        let mut work = Work::new(form);
        work.click(arrow);
        lists.is_open_with_the_mouse();
        let at = work.middle(form.first);
        work.window.pin_pointer_target(at.0, at.1).unwrap();
        // SAFETY: moves this test's own window.
        unsafe {
            let (stranger, (left, top)) = (hwnd_of(lists.stranger), work.window.client_origin());
            let flags = SWP_NOSIZE | SWP_NOACTIVATE;
            SetWindowPos(stranger, None, left + 90, top + 10, 0, 0, flags).unwrap();
        }
        let refused = work.window.pin_pointer_target(at.0, at.1).err().unwrap();
        assert_eq!(stop_of(&refused), Some(InputStop::PointerCovered));
        work.window.check_input_target().unwrap();
        form.ask(lists.field, CB_SHOWDROPDOWN, 0, 0);
    });
}

#[test]
fn the_list_of_a_field_without_the_keyboard_ends_the_input() {
    with_each_kind(|_, lists| {
        let form = &lists.form;
        let mut work = Work::new(form);
        // First it's a list that nobody knows, then one that its field has named before.
        for known in [false, true] {
            if known {
                let arrow = lists.arrow(&work);
                work.click(arrow);
                lists.is_open_with_the_mouse();
                work.window.check_input_target().unwrap();
                form.ask(lists.field, CB_SHOWDROPDOWN, 0, 0);
                form.ask(form.dialog, WM_NEXTDLGCTL, form.first, 1);
            }
            form.ask(lists.field, CB_SHOWDROPDOWN, 1, 0);
            lists.is_open_with_the_mouse();
            assert!(form.has_focus(form.first));
            let refused = work.window.check_input_target().unwrap_err();
            assert_eq!(stop_of(&refused), Some(InputStop::PointerCovered));
            lists.is_there_without_the_mouse();
            assert!(!lists.counts_as_open(&work, lists.list));
            lists.hide();
        }
    });
}

#[test]
fn a_program_that_answers_a_little_late_about_its_list_keeps_its_input() {
    let pictures: [fn(&Form) -> Work; 2] = [Work::new, Work::on_the_desktop];
    with_each_kind(|_, lists| {
        for picture in pictures {
            // The first time nobody knows the list, and then it opens again.
            for known in [false, true] {
                if !known {
                    forget();
                }
                let mut work = picture(&lists.form);
                // The pointer is on the list while it slides open.
                let (x, y) = lists.arrow(&work);
                for down in [true, false] {
                    let button = 1;
                    assert!(work.send_at_once(Event::Button { x, y, button, down }));
                }
                let (x, y) = work.middle(lists.covered);
                lists.wait_until("the list is there", || lists.covers(&work, (x, y)));
                assert!(work.send_at_once(Event::Move { x, y }));
                lists.is_open_with_the_mouse();
                // The program is busy for a moment, as some are with every choice.
                forget();
                lists.form.keep_busy(180);
                assert!(work.send(Event::Move { x, y }));
                lists.is_open_with_the_mouse();
                lists.form.ask(lists.field, CB_SHOWDROPDOWN, 0, 0);
            }
        }
    });
}

#[test]
fn a_program_that_hangs_with_an_open_list_holds_nobody_up() {
    let lists = Lists::open(KINDS[0]);
    let mut work = Work::new(&lists.form);
    let arrow = lists.arrow(&work);
    work.click(arrow);
    work.chord(&[ESCAPE]);
    assert!(!lists.is_open() && lists.form.exists());
    work.click(arrow);
    lists.is_open_with_the_mouse();
    work.window.check_input_target().unwrap();
    let form = Some(hwnd_of(lists.form.dialog));
    // SAFETY: a message without pointers to this test's own window. Its thread reads nothing
    // from then on, so no late answer can reach the place that asked.
    unsafe { PostMessageW(form, HANG, WPARAM(0), LPARAM(0)) }.unwrap();
    std::thread::sleep(PAUSE);
    // A list that is known goes on, as any other program that hangs.
    let began = Instant::now();
    work.window.check_input_target().unwrap();
    assert!(began.elapsed() < Duration::from_millis(200));
    // One that isn't gets a single wait.
    forget();
    for at in [None, Some(work.middle(lists.covered))] {
        let began = Instant::now();
        let refused = match at {
            Some((x, y)) => work.window.pin_pointer_target(x, y).err().unwrap(),
            None => work.window.check_input_target().unwrap_err(),
        };
        let took = began.elapsed();
        assert_eq!(stop_of(&refused), Some(InputStop::PointerCovered));
        assert!(
            took < Duration::from_millis(450),
            "asked once at {at:?}: {took:?}"
        );
    }
    // Nobody can close this form any more.
    std::mem::forget(lists);
    std::mem::forget(work);
}
