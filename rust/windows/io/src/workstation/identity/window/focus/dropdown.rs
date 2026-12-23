//! The open list of a classic drop-down field in the bound window.
//!
//! Windows makes this list a window of its own on the desktop, lets it slide open and gives it the
//! mouse until it closes. The keyboard stays in the field, which hands the keys on to its list. So
//! an open list is no reason to refuse the window. Any other window with the mouse still is, and
//! only the field with the keyboard can tell them apart: it is asked for its list once, and the
//! class or the place of the window alone says nothing.

use super::{
    input::{KEYBOARD_LIMIT, wait_until},
    *,
};
use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};
use windows::Win32::{
    Foundation::{LPARAM, WPARAM},
    UI::{
        Controls::COMBOBOXINFO,
        WindowsAndMessaging::{
            CB_GETCOMBOBOXINFO, CB_SHOWDROPDOWN, GA_PARENT, PostMessageW, SMTO_ABORTIFHUNG,
            SendMessageTimeoutW, WindowFromPhysicalPoint,
        },
    },
};

/// How long the program may take to say which list is its own. Windows lets a list slide open for
/// about 180 ms on most PCs, and the program answers nothing meanwhile.
const ANSWER_LIMIT: Duration = Duration::from_millis(250);

/// A field of the bound window that has the keyboard, and its open list.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct DropDown {
    field: usize,
    list: usize,
}

/// What has the keyboard and the mouse in the bound window's thread at one moment.
pub(super) struct Holders {
    pub(super) info: GUITHREADINFO,
    pub(super) focus: Option<ObservedWindow>,
    pub(super) capture: Option<ObservedWindow>,
    pub(super) drop_down: Option<DropDown>,
}

fn gui_thread_info(thread: u32) -> Result<GUITHREADINFO> {
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a live local with `cbSize` set; GetGUIThreadInfo
    // reads only GUI thread metadata into it and sends no messages.
    unsafe { GetGUIThreadInfo(thread, &mut info) }
        .context("workstation target GUI thread information is unavailable")?;
    Ok(info)
}

/// Another window of the bound window's own thread. Only such a one is worth a question.
fn is_beside(window: &ObservedWindow, expected: &WindowEvidence) -> bool {
    window.root != expected.handle
        && window.pid == expected.process.pid
        && window.thread_id == expected.thread_id
}

/// Which list belongs to this field, or 0 for everything else, which doesn't know the message. A
/// program that hangs or takes too long gives no answer, and its window is refused as before.
fn list_of(field: usize) -> Option<usize> {
    let mut info = COMBOBOXINFO {
        cbSize: size_of::<COMBOBOXINFO>() as u32,
        ..Default::default()
    };
    let mut known = 0;
    // SAFETY: two live locals. The field is in another process, so Windows copies its answer
    // over, and only while this call waits. `GetComboBoxInfo` asks the same without a limit.
    let answered = unsafe {
        SendMessageTimeoutW(
            hwnd_of(field),
            CB_GETCOMBOBOXINFO,
            WPARAM(0),
            LPARAM(&raw mut info as isize),
            SMTO_ABORTIFHUNG,
            ANSWER_LIMIT.as_millis() as u32,
            Some(&mut known),
        )
    };
    (answered.0 != 0).then(|| match known {
        0 => 0,
        _ => handle_usize(info.hwndList),
    })
}

/// The last field that has named its list. Everybody shares it, because the host binds the window
/// in front of the full desktop anew for every event.
pub(super) fn last_named() -> MutexGuard<'static, Option<DropDown>> {
    static LAST: Mutex<Option<DropDown>> = Mutex::new(None);
    LAST.lock().unwrap_or_else(PoisonError::into_inner)
}

impl DropDown {
    /// The keyboard is in the field itself or in the text inside it. Both have to be controls of
    /// the bound window, and the field has to name exactly this list.
    ///
    /// Windows makes and removes the two together, so a field that has named its list isn't asked
    /// again. With the button down on the arrow of the list's scroll bar it couldn't answer: the
    /// program says nothing for half a second, unless the button comes up.
    fn of(
        list: &ObservedWindow,
        focus: Option<&ObservedWindow>,
        expected: &WindowEvidence,
    ) -> Option<Self> {
        let focus = focus?;
        // SAFETY: GetAncestor only reads the parent relationship and sends no message.
        let parent = unsafe { GetAncestor(hwnd_of(focus.handle), GA_PARENT) };
        let parent = observe_optional_window(parent).ok().flatten();
        let fields = [Some(focus), parent.as_ref()].into_iter().flatten();
        let pair = |field: &ObservedWindow| Self {
            field: field.handle,
            list: list.handle,
        };
        let last = *last_named();
        let known = fields.clone().map(pair).find(|it| last == Some(*it));
        for field in fields {
            validate_eligible_window(field, expected, "field").ok()?;
            let is_own = match known {
                Some(known) => known == pair(field),
                // They share a thread. If one gives no answer, the other one won't either.
                None => list_of(field.handle)? == list.handle,
            };
            if is_own {
                *last_named() = Some(pair(field));
                return Some(pair(field));
            }
        }
        None
    }

    pub(super) fn is_field(self, window: Option<&ObservedWindow>) -> bool {
        window.is_some_and(|window| window.handle == self.field)
    }

    pub(super) fn is_list(self, window: Option<&ObservedWindow>) -> bool {
        window.is_some_and(|window| window.handle == self.list)
    }

    /// Close the list, as a program does it. The choice stays what the field shows. The message
    /// is posted, so whatever was typed before still reaches the list.
    pub(super) fn close(self) -> Result<()> {
        // SAFETY: a message without pointers to the field that has just named this list.
        unsafe {
            PostMessageW(
                Some(hwnd_of(self.field)),
                CB_SHOWDROPDOWN,
                WPARAM(0),
                LPARAM(0),
            )
        }
        .context(InputStop::PointerCovered)?;
        // SAFETY: takes the handle by value and only reads whether the window is visible.
        let closed = || !unsafe { IsWindowVisible(hwnd_of(self.list)) }.as_bool();
        wait_until(KEYBOARD_LIMIT, closed);
        ensure!(closed(), InputStop::PointerCovered);
        Ok(())
    }
}

impl BoundWindow {
    /// Whether this is the list of the field with the keyboard, looked at anew. Alone it doesn't
    /// prove that the list is still open. So whoever asks also compares the window with what was
    /// seen of it before, as `check_target` does.
    ///
    /// Nobody has the mouse while the list slides open. Windows also takes it from an open list for
    /// a moment whenever a button goes down on the list's scroll bar or comes up there: less than
    /// 1 ms as a rule, but 28 ms have been measured.
    pub(super) fn has_open_list(&self, list: &ObservedWindow) -> Result<bool> {
        let now = self.observe_checked_focus()?;
        let open = now
            .drop_down
            .or_else(|| DropDown::of(list, now.focus.as_ref(), &self.evidence));
        Ok(open.is_some_and(|open| open.is_list(Some(list))))
    }
}

/// Look at the focus and the mouse capture of the window's thread. The list can close at any
/// moment, so nothing may have changed while its field was asked.
pub(super) fn observe_holders(expected: &WindowEvidence) -> Result<Holders> {
    let mut info = gui_thread_info(expected.thread_id)?;
    for _ in 0..LOOKS {
        let focus = observe_optional_window(info.hwndFocus)?;
        let capture = observe_optional_window(info.hwndCapture)?;
        let beside = capture.as_ref().filter(|it| is_beside(it, expected));
        let drop_down = beside.and_then(|list| DropDown::of(list, focus.as_ref(), expected));
        let before = info;
        if beside.is_some() {
            info = gui_thread_info(expected.thread_id)?;
        }
        if (info.hwndFocus, info.hwndCapture) == (before.hwndFocus, before.hwndCapture) {
            return Ok(Holders {
                info,
                focus,
                capture,
                drop_down,
            });
        }
    }
    anyhow::bail!(InputStop::KeepsChanging)
}

/// Look at the window under a point of the screen. A list doesn't have the mouse yet while the
/// button that opened it is still down, so `focus` may first hear of it here.
pub(super) fn observe_hit(
    point: POINT,
    focus: &mut FocusObservation,
    expected: &WindowEvidence,
) -> Result<Option<ObservedWindow>> {
    // SAFETY: WindowFromPhysicalPoint is a read-only hit test for physical
    // screen coordinates and sends no messages.
    let under = || unsafe { WindowFromPhysicalPoint(point) };
    // Its field has been asked already if something beside the bound window has the mouse.
    let asked = (focus.capture.as_ref()).is_some_and(|it| is_beside(it, expected));
    let mut window = under();
    for _ in 0..LOOKS {
        let hit = observe_optional_window(window)?;
        let Some(beside) = hit.as_ref().filter(|it| is_beside(it, expected)) else {
            return Ok(hit);
        };
        if focus.drop_down.is_none() && !asked {
            focus.drop_down = DropDown::of(beside, focus.focus.as_ref(), expected);
        }
        let before = std::mem::replace(&mut window, under());
        if window == before {
            return Ok(hit);
        }
    }
    anyhow::bail!(InputStop::KeepsChanging)
}

/// A window that has the mouse or lies under the pointer: a control of the bound window, or the
/// open list that its field has named.
pub(super) fn validate_mouse_window(
    observed: &ObservedWindow,
    expected: &WindowEvidence,
    drop_down: Option<DropDown>,
    role: &'static str,
) -> Result<()> {
    if !drop_down.is_some_and(|open| open.is_list(Some(observed))) {
        return validate_eligible_window(observed, expected, role);
    }
    ensure!(
        observed.root == observed.handle,
        "workstation {role} is part of another window"
    );
    validate_own_and_usable(observed, expected, role)
}

#[cfg(test)]
mod tests {
    use super::super::tests::{valid_evidence, valid_observed};
    use super::*;

    const LIST: usize = 0x3000;

    /// As Windows makes it: directly on the desktop, with the style of a control.
    fn open_list() -> ObservedWindow {
        ObservedWindow {
            root: LIST,
            style: WS_CHILD.0 | WS_VISIBLE.0,
            ..valid_observed(LIST)
        }
    }

    #[test]
    fn only_the_list_that_the_field_names_may_have_the_mouse() {
        let expected = valid_evidence();
        let named = DropDown {
            field: 0x1100,
            list: LIST,
        };
        let check = |window: &ObservedWindow, named| {
            validate_mouse_window(window, &expected, named, "mouse capture")
        };
        check(&open_list(), Some(named)).unwrap();
        // Another window of the same thread is refused, whatever it looks like.
        assert!(check(&open_list(), None).is_err());
        let another = DropDown {
            list: LIST + 16,
            ..named
        };
        assert!(check(&open_list(), Some(another)).is_err());

        let open = open_list;
        for (label, window) in [
            (
                "another process",
                ObservedWindow {
                    pid: open().pid + 1,
                    ..open()
                },
            ),
            (
                "another thread",
                ObservedWindow {
                    thread_id: open().thread_id + 1,
                    ..open()
                },
            ),
            (
                "part of another window",
                ObservedWindow {
                    root: LIST + 16,
                    ..open()
                },
            ),
            (
                "hidden",
                ObservedWindow {
                    visible: false,
                    ..open()
                },
            ),
            (
                "disabled",
                ObservedWindow {
                    enabled: false,
                    ..open()
                },
            ),
            (
                "cloaked",
                ObservedWindow {
                    cloaked: 1,
                    ..open()
                },
            ),
            (
                "minimized",
                ObservedWindow {
                    iconic: true,
                    ..open()
                },
            ),
        ] {
            assert!(check(&window, Some(named)).is_err(), "{label}");
        }
        // The window's own controls pass and fail as without a list.
        let window = valid_observed(expected.handle);
        check(&window, Some(named)).unwrap();
        check(&window, None).unwrap();
    }

    #[test]
    fn nobody_is_asked_about_a_window_of_another_program_or_thread() {
        let expected = valid_evidence();
        assert!(is_beside(&open_list(), &expected));
        assert!(!is_beside(&valid_observed(expected.handle), &expected));
        for foreign in [
            ObservedWindow {
                pid: open_list().pid + 1,
                ..open_list()
            },
            ObservedWindow {
                thread_id: open_list().thread_id + 1,
                ..open_list()
            },
        ] {
            assert!(!is_beside(&foreign, &expected));
        }
    }
}
