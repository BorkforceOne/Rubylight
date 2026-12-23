//! Types into the form while another window of the same program is open: one that only shows
//! something, as completion lists and tool tips do, or a dialog.

use super::*;
use windows::Win32::UI::{
    Controls::{
        ICC_TAB_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TTF_ABSOLUTE, TTF_TRACK,
        TTM_ADDTOOLW, TTM_TRACKACTIVATE, TTM_TRACKPOSITION, TTS_ALWAYSTIP, TTTOOLINFOW,
    },
    Input::KeyboardAndMouse::EnableWindow,
};

type Kind = (PCWSTR, WINDOW_EX_STYLE, WINDOW_STYLE);

const SHOWS_ONLY: WINDOW_EX_STYLE =
    WINDOW_EX_STYLE(WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0 | WS_EX_TOPMOST.0);
const COMPLETION: Kind = (
    w!("LISTBOX"),
    SHOWS_ONLY,
    WINDOW_STYLE(WS_POPUP.0 | WS_BORDER.0),
);
const TOOL_TIP: Kind = (
    w!("tooltips_class32"),
    SHOWS_ONLY,
    WINDOW_STYLE(WS_POPUP.0 | TTS_ALWAYSTIP),
);
const PALETTE: Kind = (
    w!("STATIC"),
    WS_EX_TOOLWINDOW,
    WINDOW_STYLE(WS_POPUP.0 | WS_CAPTION.0),
);

/// A form and a window that belongs to it, at first beside it and hidden.
struct Owned {
    form: Form,
    window: usize,
}

impl Owned {
    fn open((class, ex, style): Kind) -> Self {
        let (says, hears) = mpsc::channel();
        let class = class.0 as usize;
        let form = Form::open_with(move |dialog| {
            let classes = INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_TAB_CLASSES,
            };
            // SAFETY: a complete live description, and a window of the form's own thread with a
            // class name that lives as long as the program.
            let window = unsafe {
                assert!(InitCommonControlsEx(&classes).as_bool());
                let class = PCWSTR(class as *const u16);
                let owner = Some(dialog);
                CreateWindowExW(
                    ex, class, None, style, 600, 80, 120, 60, owner, None, None, None,
                )
            };
            says.send(window.unwrap().0 as usize).unwrap();
        });
        let window = hears.recv().unwrap();
        Self { form, window }
    }

    fn show(&self, shown: bool) {
        let window = hwnd_of(self.window);
        // SAFETY: shows or hides this test's own window without activating it.
        unsafe {
            let _ = ShowWindow(window, if shown { SW_SHOWNA } else { SW_HIDE });
            std::thread::sleep(PAUSE);
            assert_eq!(IsWindowVisible(window).as_bool(), shown);
            assert!(IsWindowEnabled(window).as_bool());
        }
    }

    fn activate(&self, window: usize) {
        assert_ne!(self.form.ask(self.form.dialog, ACTIVATE, window, 0), 0);
        std::thread::sleep(PAUSE);
        // SAFETY: takes no arguments and only reads which window is in front.
        assert_eq!(unsafe { GetForegroundWindow() }, hwnd_of(window));
    }
}

/// Whether the form takes the keyboard, and the reason if not.
fn keyboard(work: &Work) -> Result<(), Option<InputStop>> {
    let checked = work.window.check_keyboard_target();
    checked.map_err(|refused| stop_of(&refused))
}

/// One form for each test: a program that has lost the front can't take it back for the next one.
fn leaves_the_keyboard_where_it_is(kind: Kind) {
    let owned = Owned::open(kind);
    let work = Work::new(&owned.form);
    let hidden = keyboard(&work);
    owned.show(true);
    let shown = keyboard(&work);
    owned.activate(owned.window);
    let in_front = keyboard(&work);
    owned.activate(owned.form.dialog);
    assert!(owned.form.has_focus(owned.form.first));
    let behind_again = keyboard(&work);
    assert_eq!(
        [hidden, shown, in_front, behind_again],
        [Ok(()), Ok(()), Err(Some(InputStop::NotInFront)), Ok(())],
        "hidden, shown, in front, behind again"
    );
}

#[test]
fn a_completion_list_leaves_the_keyboard_where_it_is() {
    leaves_the_keyboard_where_it_is(COMPLETION);
}

#[test]
fn a_tool_tip_leaves_the_keyboard_where_it_is() {
    let owned = Owned::open(TOOL_TIP);
    let form = &owned.form;
    let mut work = Work::new(form);
    work.chord(&[A]);
    let tip = TTTOOLINFOW {
        // Without the last field, which only newer makings of the control know.
        cbSize: (size_of::<TTTOOLINFOW>() - size_of::<usize>()) as u32,
        uFlags: TTF_TRACK | TTF_ABSOLUTE,
        hwnd: hwnd_of(form.dialog),
        uId: 1,
        lpszText: windows::core::PWSTR(w!("Tip").0.cast_mut()),
        ..Default::default()
    };
    // Windows shows a tip only itself, once it has something to say.
    let tell = |message, first, second| form.ask(owned.window, message, first, second);
    let about = &raw const tip as isize;
    assert_ne!(tell(TTM_ADDTOOLW, 0, about), 0);
    tell(TTM_TRACKPOSITION, 0, (80 << 16) | 600);
    tell(TTM_TRACKACTIVATE, 1, about);
    std::thread::sleep(PAUSE);
    // SAFETY: takes the handle of this test's own window and only looks at it.
    assert!(unsafe { IsWindowVisible(hwnd_of(owned.window)) }.as_bool());
    work.chord(&[B]);
    assert_eq!(form.texts(), ["ab", ""]);
}

#[test]
fn a_palette_leaves_the_keyboard_where_it_is() {
    leaves_the_keyboard_where_it_is(PALETTE);
}

#[test]
fn typing_goes_on_while_a_completion_list_opens_and_closes() {
    let owned = Owned::open(COMPLETION);
    let form = &owned.form;
    let mut work = Work::new(form);
    work.chord(&[A]);
    let [down, up] = [true, false].map(|down| Event::Key { code: B, down });
    assert!(work.send(down));
    owned.show(true);
    assert!(work.stands() && work.send(up));
    work.chord(&[C]);
    let second = work.middle(form.second);
    work.click(second);
    work.chord(&[A]);
    owned.show(false);
    work.chord(&[SHIFT, B]);
    assert_eq!(form.texts(), ["abc", "aB"]);
}

fn gets_no_click_that_was_meant_for_the_form(kind: Kind) {
    let owned = Owned::open(kind);
    let form = &owned.form;
    let mut work = Work::new(form);
    let [covered, free] = [form.first, form.second].map(|field| work.middle(field));
    let (left, top) = work.window.client_origin();
    let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
    // SAFETY: moves this test's own window over the first field.
    unsafe { SetWindowPos(hwnd_of(owned.window), None, left, top, 240, 45, flags) }.unwrap();
    work.chord(&[A]);
    assert!(!work.button(covered, true));
    let refused = work.window.pin_pointer_target(covered.0, covered.1).err();
    let refused = stop_of(&refused.unwrap());
    assert_eq!(refused, Some(InputStop::PointerCovered));
    work.click(free);
    work.chord(&[B]);
    assert_eq!(form.texts(), ["a", "b"]);
}

#[test]
fn a_completion_list_over_the_form_gets_no_click_that_was_meant_for_the_form() {
    gets_no_click_that_was_meant_for_the_form(COMPLETION);
}

#[test]
fn a_palette_over_the_form_gets_no_click_that_was_meant_for_the_form() {
    gets_no_click_that_was_meant_for_the_form(PALETTE);
}

#[test]
fn a_dialog_ends_the_input_and_a_held_key_comes_up() {
    let owned = Owned::open(PALETTE);
    let form = &owned.form;
    let mut work = Work::new(form);
    assert!(work.send(Event::Key {
        code: SHIFT,
        down: true
    }));
    // As Windows does it for a dialog: first the window behind takes no input any more.
    let enable = |enabled| {
        // SAFETY: a window of this very test.
        let _ = unsafe { EnableWindow(hwnd_of(form.dialog), enabled) };
    };
    enable(false);
    assert_eq!(keyboard(&work), Err(Some(InputStop::DialogOpen)));
    owned.show(true);
    owned.activate(owned.window);
    assert_eq!(keyboard(&work), Err(Some(InputStop::DialogOpen)));
    assert_eq!(work.input.recheck_input(), Ok(false));
    assert_eq!(work.input.stopped_by(), Some(InputStop::DialogOpen));

    enable(true);
    owned.show(false);
    owned.activate(form.dialog);
    let mut work = Work::new(form);
    work.chord(&[A]);
    assert_eq!(form.texts(), ["a", ""], "Shift is up again");
}
