//! The mouse on the full desktop: what it meets beside the form, and what becomes of a button that
//! is held while it leaves the form.

use super::*;
use windows::Win32::UI::Controls::{EM_GETSEL, EM_POSFROMCHAR};

/// A form with a button in its lower right corner that closes it, and another window of the same
/// program beside it.
struct Desk {
    form: Form,
    corner: usize,
    other: usize,
}

impl Desk {
    fn open() -> Self {
        let (says, hears) = mpsc::channel();
        let form = Form::open_with(move |dialog| {
            let make = |class, ex, style, [x, y, width, height]: [i32; 4], of, id: usize| {
                let id = Some(HMENU(id as *mut _));
                // SAFETY: a window of the form's own thread, with live parameters.
                unsafe {
                    CreateWindowExW(
                        ex, class, None, style, x, y, width, height, of, id, None, None,
                    )
                }
                .unwrap()
            };
            let mut area = RECT::default();
            // SAFETY: fills a live local with the size of this thread's own window.
            unsafe { GetClientRect(dialog, &mut area) }.unwrap();
            let corner = make(
                w!("BUTTON"),
                Default::default(),
                WS_CHILD | WS_VISIBLE,
                [area.right - 60, area.bottom - 30, 60, 30],
                Some(dialog),
                IDOK.0 as usize,
            );
            let other = make(
                w!("STATIC"),
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                WS_POPUP | WS_VISIBLE | WS_BORDER,
                [600, 80, 60, 60],
                None,
                0,
            );
            says.send([corner, other].map(|w| w.0 as usize)).unwrap();
        });
        let [corner, other] = hears.recv().unwrap();
        Self {
            form,
            corner,
            other,
        }
    }

    /// The other window lies over this point of the form from now on.
    fn cover(&self, work: &Work, (x, y): (u32, u32)) {
        let ((left, top), flags) = (work.window.client_origin(), SWP_NOACTIVATE);
        let (x, y) = (x as i32 + left - 10, y as i32 + top - 10);
        // SAFETY: moves this test's own window.
        unsafe { SetWindowPos(hwnd_of(self.other), None, x, y, 20, 20, flags) }.unwrap();
    }

    /// Which part of the text in the first field is marked.
    fn marked(&self) -> (usize, usize) {
        self.form.reads_all();
        let marked = self.form.ask(self.form.first, EM_GETSEL, 0, 0) as usize;
        (marked & 0xffff, marked >> 16)
    }
}

/// Places beside the form, counted from its own area: its title bar, both sides, below, the other
/// window, and the first and the last pixel of the screen. The taskbar usually has the last one.
fn beside(work: &Work) -> [(&'static str, (u32, u32)); 7] {
    let (left, top) = work.window.client_origin();
    let (width, height) = work.window.size();
    // SAFETY: only reads the size of the screen.
    let (screen_x, screen_y) =
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    [
        ("left of it", (-40, 50)),
        ("its title bar", (100, -10)),
        ("the first pixel on its right", (width as i32, 50)),
        ("below it", (100, height as i32 + 60)),
        ("the other window", (620 - left, 100 - top)),
        ("the first pixel of all", (-left, -top)),
        (
            "the last pixel of all",
            (screen_x - 1 - left, screen_y - 1 - top),
        ),
    ]
    .map(|(name, (x, y))| (name, (x as u32, y as u32)))
}

/// The worker's route asks for a pin first and leaves out what gets none. The form may change just
/// after that, so a move can come as far as the input itself.
#[track_caller]
fn meets_nobody(work: &mut Work, (x, y): (u32, u32), why: InputStop) {
    let refused = work.pin_pointer((x, y)).err().unwrap();
    assert_eq!(stop_of(&refused), Some(why));
    let moved = work.in_the_picture(Event::Move { x, y });
    assert_eq!(work.input.deliver(moved), Ok(true));
}

#[test]
fn beside_the_form_the_mouse_meets_nobody_and_typing_goes_on() {
    let desk = Desk::open();
    let mut work = Work::on_the_desktop(&desk.form);
    for (_, at) in beside(&work) {
        meets_nobody(&mut work, at, InputStop::PointerOutside);
    }
    assert!(work.stands());
    work.chord(&[A]);

    // The same while a key is held, and where another window lies over the form.
    let (code, down) = (SHIFT, true);
    assert!(work.send(Event::Key { code, down }));
    let [(_, outside), ..] = beside(&work);
    meets_nobody(&mut work, outside, InputStop::PointerOutside);
    let covered = work.middle(desk.form.first);
    desk.cover(&work, covered);
    meets_nobody(&mut work, covered, InputStop::PointerCovered);
    assert!(work.stands());
    work.chord(&[A]);
    assert_eq!(desk.form.texts(), ["aA", ""]);
}

#[test]
fn a_click_beside_the_form_reaches_nobody() {
    // Another program right below the form. It opens first, so the form is in front.
    let below = Form::open();
    let (x, y, flags) = (80, 320, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    // SAFETY: moves this test's own window.
    unsafe { SetWindowPos(hwnd_of(below.dialog), None, x, y, 0, 0, flags) }.unwrap();
    let desk = Desk::open();
    // The worker's route asks for a pin and leaves the press out without one. Should it come
    // further, the input itself refuses it.
    let refuses = |name: &str, at: (u32, u32), why: InputStop| {
        let mut work = Work::on_the_desktop(&desk.form);
        let refused = work.pin_pointer(at).err().expect(name);
        assert_eq!(stop_of(&refused), Some(why), "{name}");
        let ((x, y), button, down) = (at, 1, true);
        let press = work.in_the_picture(Event::Button { x, y, button, down });
        assert_eq!(work.input.deliver(press), Ok(false), "{name}");
        assert_eq!(work.input.stopped_by(), Some(why), "{name}");
        for form in [&desk.form, &below] {
            let clicks = form.clicks();
            assert!(clicks.is_empty(), "{name}: {clicks:?}");
        }
    };
    let mut work = Work::on_the_desktop(&desk.form);
    for (name, at) in beside(&work) {
        refuses(name, at, InputStop::PointerOutside);
    }
    let field = work.middle(below.first);
    refuses("a field down there", field, InputStop::PointerOutside);
    let covered = work.middle(desk.form.first);
    desk.cover(&work, covered);
    refuses("under another window", covered, InputStop::PointerCovered);

    // A click that is meant for the form does get there.
    let second = work.middle(desk.form.second);
    work.click(second);
    let clicks = desk.form.clicks().into_iter();
    let clicks: Vec<_> = clicks.map(|(at, kind, _)| (at, kind)).collect();
    let got = [WM_LBUTTONDOWN, WM_LBUTTONUP].map(|kind| (desk.form.second, kind));
    assert_eq!(clicks, got);
}

/// Nobody lets go of it: the PC is locked or the stream ends.
#[test]
fn a_button_held_beside_the_form_comes_up_there_when_the_input_ends() {
    let desk = Desk::open();
    let form = &desk.form;
    let mut work = Work::on_the_desktop(form);
    work.chord(&[A]);
    let corner = work.middle(desk.corner);
    let (width, height) = work.window.size();
    // Right of the button in the corner, below it, and far away from the form.
    for (outside, comes_up) in [
        ((width, corner.1), (60, 15)),
        ((corner.0, height), (30, 30)),
        ((width + 300, height + 200), (60, 30)),
    ] {
        let mut work = Work::on_the_desktop(form);
        assert!(work.button(corner, true));
        let (x, y) = outside;
        assert!(work.send(Event::Move { x, y }));
        assert_eq!(Box::new(work.input).close(), Ok(()));
        let got = [
            (desk.corner, WM_LBUTTONDOWN, (30, 15)),
            (desk.corner, WM_LBUTTONUP, comes_up),
        ];
        assert_eq!(form.clicks(), got);
        assert!(form.exists(), "nobody pressed the button");
        let seen = work.window.observe_checked_focus().unwrap();
        assert!(seen.capture.is_none());
    }
    // What was marked in a field stays so, and the next click and letter go on as ever.
    let mut work = Work::on_the_desktop(form);
    let first = work.middle(form.first);
    assert!(work.button(first, true));
    let [(_, (x, y)), ..] = beside(&work);
    assert!(work.send(Event::Move { x, y }));
    assert_eq!(desk.marked(), (0, 1));
    assert_eq!(Box::new(work.input).close(), Ok(()));
    let clicks = form.clicks();
    let [(_, WM_LBUTTONDOWN, _), (at, WM_LBUTTONUP, (x, _))] = clicks[..] else {
        panic!("{clicks:?}");
    };
    assert!(at == form.first && x < 0, "{clicks:?}");
    assert_eq!(desk.marked(), (0, 1));
    let mut work = Work::on_the_desktop(form);
    let second = work.middle(form.second);
    work.click(second);
    work.chord(&[B]);
    assert_eq!(form.texts(), ["a", "b"]);
}

#[test]
fn a_button_held_beside_the_form_ends_with_the_form() {
    let next = Form::open();
    let desk = Desk::open();
    let form = &desk.form;
    let mut work = Work::on_the_desktop(form);
    let first = work.middle(form.first);
    assert!(work.button(first, true));
    let [(_, (x, y)), ..] = beside(&work);
    assert!(work.send(Event::Move { x, y }));
    // It closes. Only the program in front can say which one comes next.
    assert_ne!(form.ask(form.dialog, ACTIVATE, next.dialog, 0), 0);
    form.ask(form.dialog, WM_COMMAND, IDOK.0 as usize, 0);
    std::thread::sleep(PAUSE);
    assert!(!form.exists());
    assert_eq!(work.input.recheck_input(), Ok(false));
    assert_eq!(work.input.stopped_by(), Some(InputStop::WindowChanged));
    assert_eq!(Box::new(work.input).close(), Ok(()));
    // The next program gets nothing of it and finds no button down.
    assert!(next.clicks().is_empty());
    let mut work = Work::on_the_desktop(&next);
    let second = work.middle(next.second);
    work.click(second);
    work.chord(&[A]);
    assert_eq!(next.texts(), ["", "a"]);
}

#[test]
fn text_is_marked_while_the_mouse_is_beside_the_form_and_lets_go_there() {
    let desk = Desk::open();
    let mut work = Work::on_the_desktop(&desk.form);
    for code in [A, B, C] {
        work.chord(&[code]);
    }
    // Between the first and the second letter, and between the second and the third one. The
    // field begins 100 pixels left of its middle.
    let (middle, y) = work.middle(desk.form.first);
    let [start, next] = [1, 2].map(|letter| {
        let place = desk.form.ask(desk.form.first, EM_POSFROMCHAR, letter, 0) as u32;
        (middle - 100 + 1 + (place & 0xffff), y)
    });
    for (name, (x, y)) in beside(&work) {
        assert!(work.button(start, true), "{name}");
        assert_eq!(desk.marked(), (1, 1), "{name}");
        let is_left = (x as i32) < start.0 as i32;
        let marked = if is_left { (0, 1) } else { (1, 3) };
        assert!(work.send(Event::Move { x, y }), "{name}");
        assert_eq!(desk.marked(), marked, "{name}");
        assert!(work.button((x, y), false), "{name}");
        assert_eq!(desk.marked(), marked, "{name}");
    }
    // The other window comes over the letters while the button is held.
    assert!(work.button(start, true));
    desk.cover(&work, start);
    let (x, y) = next;
    assert!(work.send(Event::Move { x, y }));
    assert!(work.button(next, false));
    assert_eq!(desk.marked(), (1, 2));
    work.chord(&[A]);
    assert_eq!(desk.form.texts()[0], "aac");
}

#[test]
fn a_button_at_the_edge_of_the_form_is_not_pressed_by_letting_go_outside() {
    let desk = Desk::open();
    let mut work = Work::on_the_desktop(&desk.form);
    // The button takes the mouse for itself. The form right above it doesn't.
    let corner = work.middle(desk.corner);
    let (width, height) = work.window.size();
    for start in [corner, (corner.0, corner.1 - 30)] {
        for (x, y) in [
            (width, corner.1),
            (corner.0, height),
            (width + 300, height + 200),
        ] {
            assert!(work.button(start, true));
            assert!(work.send(Event::Move { x, y }));
            let (dx, dy) = (0, -120);
            let wheel = work.in_the_picture(Event::Wheel { x, y, dx, dy });
            assert_eq!(work.input.deliver(wheel), Ok(true));
            assert!(work.button((x, y), false));
            assert!(desk.form.exists(), "{x}, {y}");
        }
    }
    // Let go on the button itself, it closes the form.
    assert!(work.button(corner, true));
    work.button(corner, false);
    wait_until(Duration::from_secs(5), || !desk.form.exists());
    assert!(!desk.form.exists());
}

/// It reads the press only after the mouse has left.
#[test]
fn a_quick_drag_out_of_a_busy_form_presses_nothing() {
    let desk = Desk::open();
    let form = &desk.form;
    // The person lets go out there, or the input ends before that.
    for events in [3, 2] {
        let mut work = Work::on_the_desktop(form);
        let corner = work.middle(desk.corner);
        let (x, y) = (work.window.size().0, corner.1);
        let button = |(x, y), down| {
            let button = 1;
            Event::Button { x, y, button, down }
        };
        let drag = [
            button(corner, true),
            Event::Move { x, y },
            button((x, y), false),
        ];
        form.keep_busy(200);
        for &event in &drag[..events] {
            assert!(work.send_at_once(event));
        }
        assert_eq!(Box::new(work.input).close(), Ok(()));
        let got = [
            (desk.corner, WM_LBUTTONDOWN, (30, 15)),
            (desk.corner, WM_LBUTTONUP, (60, 15)),
        ];
        assert_eq!(form.clicks(), got);
        assert!(form.exists(), "nobody pressed the button");
    }
}

#[test]
fn what_is_held_beside_the_form_ends_when_another_window_comes_to_the_front() {
    // The next form opens before the last ones close. Windows lets only the program in front bring
    // another window there.
    let mut last = None;
    for button in [true, false] {
        let desk = Desk::open();
        drop(last.take());
        let mut work = Work::on_the_desktop(&desk.form);
        let first = work.middle(desk.form.first);
        let [(_, outside), ..] = beside(&work);
        let [within, outside] =
            [first, outside].map(|(x, y)| work.in_the_picture(Event::Move { x, y }));
        let (code, down) = (SHIFT, true);
        assert!(if button {
            work.button(first, true)
        } else {
            work.send(Event::Key { code, down })
        });
        assert_eq!(work.input.deliver(outside), Ok(true));
        assert!(work.stands());

        let other = Form::open();
        assert!(!work.pinned(None));
        let moved = if button { outside } else { within };
        assert_eq!(work.input.deliver(moved), Ok(false));
        assert_eq!(work.input.stopped_by(), Some(InputStop::NotInFront));
        last = Some((desk, other));
    }
}

/// Only where it would go: a test never moves a real pen on somebody's PC.
#[test]
fn a_pen_that_draws_out_of_the_form_stays_where_it_left_it() {
    let desk = Desk::open();
    let mut work = Work::on_the_desktop(&desk.form);
    let [first, second] = [desk.form.first, desk.form.second].map(|field| work.middle(field));
    desk.cover(&work, first);
    let [(_, outside), ..] = beside(&work);
    let [covered, last, outside] = [first, second, outside].map(|at| work.point(at));
    let next = (last.0 + 5, last.1);
    let ((x, y), input) = (last, &mut work.input);
    let hit = input.checked_pointer(x, y).unwrap().hit.unwrap();
    input.pen_target = Some(PenTarget { x, y, hit });
    let goes = [
        (true, next),
        (true, outside),
        (true, covered),
        (false, outside),
    ]
    .map(|(draws, (x, y))| {
        input.pen_state.in_contact = draws;
        input.pen_point(x, y)
    });
    // Nothing was drawn, so nothing has to be lifted.
    (input.pen_state, input.pen_target) = (PenState::default(), None);
    assert_eq!(goes, [next, last, last, outside]);
}
