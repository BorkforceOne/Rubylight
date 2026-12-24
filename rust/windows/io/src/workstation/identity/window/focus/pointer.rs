//! The pointer of Work's own session.
//!
//! Work posts the mouse to the approved window and never injects it. So the pointer that Windows
//! knows stays where the session began, in the middle of the screen. While a button is down, an
//! open list asks Windows for it, again and again. It found the pointer above itself and scrolled
//! back while its arrow was held. So as long as a button is held on an open list, this pointer
//! goes along.
//!
//! Then it returns to where it was. A list that opens right under it marks the line there, and
//! Enter would choose that one. Windows also tells the program under the pointer of every window
//! that opens or closes, with a mouse move that says that no button is down, because it knows
//! nothing of a posted press. In the middle of a drag that would end the drag.
//!
//! Whoever sits at the PC has another session with a pointer of its own.

use super::*;
use windows::Win32::UI::WindowsAndMessaging::{GetPhysicalCursorPos, SetPhysicalCursorPos};

/// Where the pointer was before it went along, for as long as it does.
#[derive(Default)]
pub(super) struct Pointer(Option<(i32, i32)>);

impl Pointer {
    /// Take it to a point of the screen. The mouse itself arrives without it, so a refusal ends
    /// nothing.
    pub(super) fn bring(&mut self, x: i32, y: i32) {
        let mut at = POINT::default();
        // SAFETY: fills a live local with the place of this very session's pointer.
        if unsafe { GetPhysicalCursorPos(&mut at) }.is_err() {
            return;
        }
        self.0.get_or_insert((at.x, at.y));
        // Windows tells the program of each step, also of one to the same place.
        if (at.x, at.y) != (x, y) {
            set(x, y);
        }
    }

    pub(super) fn is_away(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn returns(&mut self) {
        if let Some((x, y)) = self.0.take() {
            set(x, y);
        }
    }
}

fn set(x: i32, y: i32) {
    // SAFETY: takes two numbers. It moves the pointer of the session that this process is in, and
    // that is Work's own: the endpoint checks it before each event, and it never changes.
    let _ = unsafe { SetPhysicalCursorPos(x, y) };
}
