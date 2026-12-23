//! Keys for one program, with the Shift, Ctrl and Alt that are held.
//!
//! Work posts keys to the approved window and never injects them: injected keys go to whatever
//! is in front, and Ctrl+Esc or the Windows key would open the shell past the approved programs.
//! A posted Ctrl changes nothing that a program asks for, though, so Ctrl+C would type "c".
//! While one of these keys is held, the worker's thread therefore shares its input state with
//! the window's thread and shows it as down there. Windows resets that state whenever threads
//! are joined or parted, so they stay joined until the last one is up.

use super::hwnd_of;
use anyhow::{Context, Result, ensure};
use butterpollo_input_policy::hid_keymap::keyboard_scancode;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{LPARAM, WPARAM},
    System::Threading::{AttachThreadInput, GetCurrentThreadId, SwitchToThread},
    UI::{
        Input::KeyboardAndMouse::{
            GetKeyboardLayout, GetKeyboardState, HKL, MAPVK_VSC_TO_VK_EX, MapVirtualKeyExW,
            SetKeyboardState, ToUnicodeEx, VIRTUAL_KEY, VK_CONTROL, VK_DECIMAL, VK_LCONTROL,
            VK_LMENU, VK_LSHIFT, VK_MENU, VK_NUMPAD0, VK_NUMPAD1, VK_RCONTROL, VK_RMENU, VK_RSHIFT,
            VK_SHIFT,
        },
        WindowsAndMessaging::{
            GetWindowThreadProcessId, MSG, PM_NOREMOVE, PeekMessageW, SMTO_ABORTIFHUNG,
            SendMessageTimeoutW, WM_KEYDOWN, WM_KEYUP, WM_MOUSEMOVE, WM_NULL, WM_SYSKEYDOWN,
            WM_SYSKEYUP, WM_USER,
        },
    },
};

/// How long a change of the held keys waits for a program to read what was sent before it. On a
/// busy PC a program easily needs half of this.
const READ_LIMIT: Duration = Duration::from_millis(100);
/// Of more messages than this, only the last ones are waited for.
const MOST_UNREAD: usize = 20;
/// A program asks for its next message up to this often for each one: a key also becomes a
/// character, and many look before they take it.
const TURNS_PER_MESSAGE: usize = 3;
/// A program that answers for this long is taken to have read what is older than `READ_LIMIT`,
/// even if it asks only once a frame. After a longer hang in which somebody typed on, that can be
/// wrong. Of what is newer, one is counted as read with each answer.
const CAUGHT_UP: Duration = Duration::from_millis(60);
/// `ToUnicodeEx` leaves the keyboard's state, such as a dead key, alone.
const KEEP_STATE: u32 = 1 << 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Control {
    Key(u16),
    Button(u16),
}

#[derive(Clone, Copy)]
pub(super) struct Message(pub(super) u32, pub(super) usize, pub(super) isize);

/// The held keys from left Ctrl (0xe0) to right Alt (0xe6), one bit each. The Windows keys are
/// left out: they belong to the shell, not to a program.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Modifiers(u8);

impl Modifiers {
    const CTRL: u8 = 0x11;
    const SHIFT: u8 = 0x22;
    const ALT: u8 = 0x44;
    const RIGHT_ALT: u8 = 0x40;
    const SHORTCUT: u8 = Self::CTRL | Self::ALT;

    fn bit(code: u16) -> u8 {
        match code {
            0xe0..=0xe2 | 0xe4..=0xe6 => 1 << (code - 0xe0),
            _ => 0,
        }
    }

    pub(super) fn of(held: impl IntoIterator<Item = u16>) -> Self {
        Self(
            held.into_iter()
                .fold(0, |bits, code| bits | Self::bit(code)),
        )
    }

    /// The same after this key went down or up.
    pub(super) fn after(self, code: u16, down: bool) -> Self {
        let bit = Self::bit(code);
        Self(if down { self.0 | bit } else { self.0 & !bit })
    }

    /// The right Alt key is AltGr in many layouts, which means Ctrl and Alt to a program.
    fn on(self, layout: HKL) -> Self {
        let alt_gr = self.0 & Self::RIGHT_ALT != 0 && self.0 & Self::CTRL == 0;
        Self(self.0 | u8::from(alt_gr && has_alt_gr(layout)))
    }

    pub(super) fn alt(self) -> bool {
        self.any(Self::ALT)
    }

    fn any(self, keys: u8) -> bool {
        self.0 & keys != 0
    }

    fn write(self, state: &mut [u8; 256]) {
        for (key, bits) in [
            (VK_CONTROL, Self::CTRL),
            (VK_LCONTROL, 0x01),
            (VK_RCONTROL, 0x10),
            (VK_SHIFT, Self::SHIFT),
            (VK_LSHIFT, 0x02),
            (VK_RSHIFT, 0x20),
            (VK_MENU, Self::ALT),
            (VK_LMENU, 0x04),
            (VK_RMENU, 0x40),
        ] {
            let key = &mut state[usize::from(key.0)];
            *key = (*key & 0x7f) | (u8::from(self.any(bits)) << 7);
        }
    }
}

/// Whether some key of the layout types a character with Ctrl and Alt held.
fn has_alt_gr(layout: HKL) -> bool {
    let mut state = [0; 256];
    Modifiers(0x41).write(&mut state);
    (0x20..=0xfe).any(|key| {
        let mut text = [0; 8];
        // SAFETY: reads two live locals of the right size and changes no keyboard state.
        let typed = unsafe { ToUnicodeEx(key, 0, &state, &mut text, KEEP_STATE, Some(layout)) };
        typed != 0 && text[0] >= 0x20
    })
}

/// The keyboard layout of the program's thread. A console window has none to show.
fn layout_of(thread: u32) -> HKL {
    // SAFETY: only reads which layout a thread uses.
    unsafe {
        let layout = GetKeyboardLayout(thread);
        if layout.is_invalid() {
            GetKeyboardLayout(0)
        } else {
            layout
        }
    }
}

/// The message for one key while `held` is down, as Windows would send it to this thread's
/// window. Only Alt itself comes up as an ordinary key: a program would open its menu bar.
pub(super) fn key(
    code: u16,
    down: bool,
    repeat: bool,
    held: Modifiers,
    thread: u32,
) -> Result<Message> {
    let (scan, extended) = keyboard_scancode(u8::try_from(code)?).context("unsupported key")?;
    let layout = layout_of(thread);
    // SAFETY: a numeric translation only, on the child worker.
    let vk = unsafe {
        MapVirtualKeyExW(
            u32::from(scan) | if extended { 0xe000 } else { 0 },
            MAPVK_VSC_TO_VK_EX,
            Some(layout),
        )
    };
    ensure!((1..=255).contains(&vk));
    // Programs look for these three. The scan code and the extended bit tell left from right.
    let vk = match VIRTUAL_KEY(vk as u16) {
        VK_LSHIFT | VK_RSHIFT => VK_SHIFT,
        VK_LCONTROL | VK_RCONTROL => VK_CONTROL,
        VK_LMENU | VK_RMENU => VK_MENU,
        // Without the lock, Windows takes the numeric pad for arrows, Home and End.
        _ if (0x59..=0x61).contains(&code) => VIRTUAL_KEY(VK_NUMPAD1.0 + code - 0x59),
        _ if code == 0x62 => VK_NUMPAD0,
        _ if code == 0x63 => VK_DECIMAL,
        other => other,
    };
    let held = held.on(layout);
    let with_alt = held.any(Modifiers::ALT) && !held.any(Modifiers::CTRL);
    let bits = 1
        | (u32::from(scan) << 16)
        | (u32::from(extended) << 24)
        | (u32::from(with_alt) << 29)
        | (u32::from(repeat || !down) << 30)
        | (u32::from(!down) << 31);
    let message = match (with_alt, down) {
        (false, true) => WM_KEYDOWN,
        (false, false) => WM_KEYUP,
        (true, true) => WM_SYSKEYDOWN,
        (true, false) => WM_SYSKEYUP,
    };
    Ok(Message(message, usize::from(vk.0), bits as isize))
}

/// The worker's thread and the thread of the approved window, joined. Parted again when dropped,
/// whatever happened in between.
struct Joined {
    own: u32,
    window: u32,
}

impl Joined {
    fn new(window: u32) -> Result<Self> {
        // SAFETY: looks at this thread's own queue, which creates it, and reads a thread ID.
        let own = unsafe {
            let _ = PeekMessageW(&mut MSG::default(), None, WM_USER, WM_USER, PM_NOREMOVE);
            GetCurrentThreadId()
        };
        ensure!(window != 0 && window != own, "no thread to share keys with");
        // SAFETY: two thread IDs. Neither thread waits for the other.
        unsafe { AttachThreadInput(own, window, true) }
            .ok()
            .context("the window's keys can't be shared")?;
        Ok(Self { own, window })
    }

    fn show(&self, held: Modifiers) -> Result<()> {
        let mut state = [0; 256];
        // SAFETY: a live local of the size that both calls ask for.
        unsafe {
            GetKeyboardState(&mut state)?;
            held.on(layout_of(self.window)).write(&mut state);
            SetKeyboardState(&state)?;
        }
        Ok(())
    }
}

impl Drop for Joined {
    fn drop(&mut self) {
        // SAFETY: reads a thread ID, and parts exactly the two threads joined above.
        unsafe {
            // Elsewhere this would change the keys of a thread that has nothing to do with it.
            if GetCurrentThreadId() == self.own {
                let _ = self.show(Modifiers::default());
            }
            let _ = AttachThreadInput(self.own, self.window, false);
        }
    }
}

/// What the program sees as held, and how much it may not have read yet.
#[derive(Default)]
pub(super) struct SharedKeys {
    window: usize,
    thread: u32,
    joined: Option<Joined>,
    shown: Modifiers,
    /// When each key and button was sent, and each move of the mouse before one of them.
    unread: VecDeque<Instant>,
    /// Moves after the last of these. Nobody waits for them.
    moves: VecDeque<Instant>,
    /// What was sent last may move the focus or the mouse to another control.
    may_move: bool,
    /// A Ctrl or Alt that was left out, and everything pressed with it.
    muted: Vec<Control>,
}

impl SharedKeys {
    /// Show the window's thread what is held from now on. The caller has just checked the window.
    ///
    /// False if Ctrl or Alt would also reach letters that the program hasn't read: a "w" would
    /// become Ctrl+W. The caller then mutes the key. A window that can't share its keys, such as
    /// a console, gets them without.
    #[must_use]
    pub(super) fn show(&mut self, window: usize, thread: u32, held: Modifiers) -> bool {
        self.aim(window, thread);
        if held == self.shown {
            return true;
        }
        let read = self.wait_until_read(READ_LIMIT);
        if !read && Modifiers(held.0 & !self.shown.0).any(Modifiers::SHORTCUT) {
            return false;
        }
        if held == Modifiers::default() {
            self.part();
            return true;
        }
        let joined = self.joined.take().or_else(|| Joined::new(thread).ok());
        // One that can't show them is parted here.
        self.joined = joined.filter(|joined| joined.show(held).is_ok());
        self.shown = held;
        true
    }

    /// Everything from now on goes to this window.
    pub(super) fn aim(&mut self, window: usize, thread: u32) {
        if self.thread != thread {
            self.let_go();
            self.thread = thread;
            self.unread.clear();
            self.moves.clear();
            // A worker that was ended while Ctrl was held left it down there. This resets it.
            drop(Joined::new(thread));
        }
        self.window = window;
    }

    /// Nothing is held any more for the program, once it has read what was sent before.
    pub(super) fn let_go(&mut self) {
        if self.joined.is_some() {
            self.wait_until_read(READ_LIMIT);
        }
        self.part();
    }

    fn part(&mut self) {
        self.joined = None;
        self.shown = Modifiers::default();
    }

    pub(super) fn posted(&mut self, message: u32) {
        let now = Instant::now();
        if message == WM_MOUSEMOVE {
            self.moves.push_back(now);
        } else {
            self.unread.append(&mut self.moves);
            self.unread.push_back(now);
        }
        for sent in [&mut self.unread, &mut self.moves] {
            sent.drain(..sent.len().saturating_sub(MOST_UNREAD));
        }
    }

    pub(super) fn may_move(&mut self) {
        self.may_move = true;
    }

    /// Before the next press looks for its control: a letter typed right behind Tab belongs in the
    /// next field.
    pub(super) fn wait_until_moved(&mut self) {
        if std::mem::take(&mut self.may_move) {
            self.wait_until_read(READ_LIMIT);
        }
    }

    /// Leave this key out until it comes up.
    pub(super) fn mute(&mut self, control: Control) {
        self.muted.push(control);
    }

    pub(super) fn unmute_all(&mut self) {
        self.muted.clear();
    }

    /// Whether this belongs to a Ctrl or Alt that was left out. `held` is what the program has
    /// already seen go down, so it also sees it come up.
    pub(super) fn swallows(&mut self, control: Control, down: bool, held: bool) -> bool {
        if let Some(i) = self.muted.iter().position(|&muted| muted == control) {
            if !down {
                self.muted.remove(i);
            }
            return true;
        }
        let shortcut = self.muted.iter().any(
            |muted| matches!(muted, Control::Key(code) if Modifiers::bit(*code) & Modifiers::SHORTCUT != 0),
        );
        if shortcut && down && !held {
            self.mute(control);
            return true;
        }
        false
    }

    /// Whether the program has read everything within this time. It answers `WM_NULL` each time
    /// it asks for a message. The wait holds the worker up, so it always ends.
    fn wait_until_read(&mut self, limit: Duration) -> bool {
        let began = Instant::now();
        let window = hwnd_of(self.window);
        // SAFETY: only reads which thread a window belongs to, 0 if it is gone.
        if unsafe { GetWindowThreadProcessId(window, None) } != self.thread {
            return false;
        }
        let new = (self.unread.iter())
            .filter(|sent| sent.elapsed() < READ_LIMIT)
            .count();
        let mut first = None;
        for answers in 0..=self.unread.len() * TURNS_PER_MESSAGE {
            if answers > new.max(TURNS_PER_MESSAGE - 1)
                && first.is_some_and(|first: Instant| first.elapsed() >= CAUGHT_UP)
            {
                break;
            }
            let left = limit.saturating_sub(began.elapsed()).as_millis() as u32;
            // SAFETY: a message without pointers that does nothing, with a time limit.
            let answered = left != 0
                && unsafe {
                    SendMessageTimeoutW(
                        window,
                        WM_NULL,
                        WPARAM(0),
                        LPARAM(0),
                        SMTO_ABORTIFHUNG,
                        left,
                        None,
                    )
                }
                .0 != 0;
            if !answered {
                return false;
            }
            first.get_or_insert_with(Instant::now);
            // On the same core the program would answer again before it takes its next message.
            // SAFETY: only lets another thread run.
            let _ = unsafe { SwitchToThread() };
        }
        self.unread.clear();
        true
    }
}

#[cfg(test)]
mod tests;
