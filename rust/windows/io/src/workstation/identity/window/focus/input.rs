//! Window-addressed input inside the supervised child. A focus transition
//! never redirects a release to the new foreground window.

use super::*;
use butterpollo_input_policy::hid_keymap::{HidKey, from_scancode};
use butterpollo_session::workstation::{
    presentation::feed::input::{Endpoint, Event},
    provider::ProviderError,
};
use windows::Win32::{
    Foundation::{LPARAM, WPARAM},
    Graphics::Gdi::ScreenToClient,
    UI::{
        Input::KeyboardAndMouse::{MAPVK_VSC_TO_VK_EX, MapVirtualKeyW},
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    Key(u16),
    Button(u16),
}
struct Held {
    control: Control,
    target: ObservedWindow,
    up: Message,
}
#[derive(Clone, Copy)]
struct Message(u32, usize, isize);

/// Shares the capture's process and worker pins. No global input device or
/// virtual HID is opened. Supports applications consuming Win32 messages.
pub struct WindowInput {
    window: BoundWindow,
    held: Vec<Held>,
    desktop_origin: Option<(i32, i32)>,
    retired: bool,
    thread: std::thread::ThreadId,
}

impl BoundWindow {
    /// Only a new controller input binding may request activation. A
    /// background video subscription must never move keyboard focus.
    pub fn activate_for_control(&self) -> Result<()> {
        self.worker.require_supervised_child()?;
        self.recheck_worker(&self.worker)?;
        self.require_main_window()?;
        let root = hwnd_of(self.handle());
        // SAFETY: this exact root belongs to the pinned child process
        // and input desktop. Windows can deny foreground transfer.
        unsafe {
            if GetForegroundWindow() != root {
                ensure!(
                    SetForegroundWindow(root).as_bool(),
                    "Windows denied child focus"
                );
            }
        }
        self.recheck_worker(&self.worker)?;
        self.check_keyboard_target()
    }

    pub fn private_input(&self) -> Result<WindowInput> {
        self.recheck()?;
        self.worker.require_supervised_child()?;
        Ok(WindowInput {
            window: self.clone_pinned_window()?,
            held: vec![],
            desktop_origin: None,
            retired: false,
            thread: std::thread::current().id(),
        })
    }
    pub fn request_close(&self) -> Result<()> {
        self.worker.require_supervised_child()?;
        self.recheck_worker(&self.worker)?;
        self.require_main_window()?;
        // SAFETY: the freshly validated root is the only recipient. WM_CLOSE
        // allows the application to refuse or ask about unsaved changes.
        unsafe { PostMessageW(Some(hwnd_of(self.handle())), WM_CLOSE, WPARAM(0), LPARAM(0))? };
        Ok(())
    }
}

fn key(code: u16, down: bool, repeat: bool) -> Result<Message> {
    let usage = HidKey::Keyboard(u8::try_from(code)?);
    let (scan, extended) = [false, true]
        .into_iter()
        .find_map(|ext| {
            (1..=0x7f)
                .find(|&n| from_scancode(n, ext) == Some(usage))
                .map(|n| (n, ext))
        })
        .context("unsupported key")?;
    // SAFETY: a numeric translation only, on the child worker.
    let vk = unsafe {
        MapVirtualKeyW(
            u32::from(scan) | if extended { 0xe000 } else { 0 },
            MAPVK_VSC_TO_VK_EX,
        )
    };
    ensure!((1..=255).contains(&vk));
    let bits = 1
        | (u32::from(scan) << 16)
        | (u32::from(extended) << 24)
        | (u32::from(repeat || !down) << 30)
        | (u32::from(!down) << 31);
    Ok(Message(
        if down { WM_KEYDOWN } else { WM_KEYUP },
        vk as usize,
        bits as isize,
    ))
}

fn packed(x: i32, y: i32) -> Result<isize> {
    Ok((i16::try_from(x)? as u16 as u32 | ((i16::try_from(y)? as u16 as u32) << 16)) as isize)
}
fn button(code: u16, down: bool, point: isize, mask: usize) -> Result<Message> {
    let (press, release, extra) = match code {
        1 => (WM_LBUTTONDOWN, WM_LBUTTONUP, 0),
        2 => (WM_MBUTTONDOWN, WM_MBUTTONUP, 0),
        3 => (WM_RBUTTONDOWN, WM_RBUTTONUP, 0),
        4 | 5 => (WM_XBUTTONDOWN, WM_XBUTTONUP, usize::from(code - 3) << 16),
        _ => anyhow::bail!("unsupported button"),
    };
    Ok(Message(
        if down { press } else { release },
        mask | extra,
        point,
    ))
}
fn mask(button: u16) -> usize {
    match button {
        1 => 1,
        2 => 16,
        3 => 2,
        4 => 32,
        5 => 64,
        _ => 0,
    }
}

impl WindowInput {
    /// Coordinates for the full desktop are relative to its monitor.
    pub fn for_monitor(mut self, origin: (i32, i32)) -> Self {
        self.desktop_origin = Some(origin);
        self
    }

    fn refresh_desktop(&mut self) -> Result<()> {
        if self.desktop_origin.is_some() && self.held.is_empty() {
            ensure!(!self.retired && self.thread == std::thread::current().id());
            self.window = self.window.worker.desktop_foreground()?;
        }
        Ok(())
    }

    fn check(&self) -> Result<()> {
        ensure!(!self.retired && self.thread == std::thread::current().id());
        self.window.recheck()?;
        self.window.worker.require_supervised_child()
    }
    fn post(&self, target: &ObservedWindow, message: Message) -> Result<()> {
        self.check()?;
        ensure!(
            target.pid == self.window.pid()
                && target.root == self.window.handle()
                && target.thread_id == self.window.evidence.thread_id
                && observe_window_metadata(target.handle)? == *target
        );
        // SAFETY: only scalar messages to the saved process, GUI thread and
        // control. Never dispatch to NULL, broadcast, or a new focus owner.
        unsafe {
            PostMessageW(
                Some(hwnd_of(target.handle)),
                message.0,
                WPARAM(message.1),
                LPARAM(message.2),
            )?
        };
        Ok(())
    }
    fn held_mask(&self) -> usize {
        self.held.iter().fold(0, |bits, held| {
            bits | match held.control {
                Control::Button(n) => mask(n),
                Control::Key(0xe0 | 0xe4) => 8,
                Control::Key(0xe1 | 0xe5) => 4,
                _ => 0,
            }
        })
    }
    fn apply(
        &mut self,
        control: Control,
        down: bool,
        target: ObservedWindow,
        pressed: Message,
        up: Message,
    ) -> Result<()> {
        let found = self.held.iter().position(|h| h.control == control);
        if let Some(i) = found {
            ensure!(self.held[i].target == target && (!down || matches!(control, Control::Key(_))));
        } else {
            ensure!(down)
        }
        self.post(&target, if down { pressed } else { up })?;
        if let Some(i) = found {
            if !down {
                self.held.remove(i);
            }
        } else {
            self.held.push(Held {
                control,
                target,
                up,
            });
        }
        Ok(())
    }
    fn point(&self, x: u32, y: u32) -> Result<(ObservedWindow, isize, isize)> {
        let (x, y) = if let Some((left, top)) = self.desktop_origin {
            let (cx, cy) = self.window.client_origin();
            (
                (i64::from(x) + i64::from(left) - i64::from(cx)).try_into()?,
                (i64::from(y) + i64::from(top) - i64::from(cy)).try_into()?,
            )
        } else {
            (x, y)
        };
        let p = self.window.observe_checked_pointer(x, y)?;
        let hit = p.hit.context("pointer missed")?;
        let mut pt = POINT {
            x: p.screen_x,
            y: p.screen_y,
        };
        // SAFETY: this is a live local point and the exact verified hit.
        ensure!(unsafe { ScreenToClient(hwnd_of(hit.handle), &mut pt) }.as_bool());
        Ok((hit, packed(pt.x, pt.y)?, packed(p.screen_x, p.screen_y)?))
    }
    pub fn wheel(&mut self, x: u32, y: u32, delta: i16, horizontal: bool) -> Result<()> {
        self.refresh_desktop()?;
        self.check()?;
        ensure!(delta != 0);
        let (target, _, point) = self.point(x, y)?;
        self.post(
            &target,
            Message(
                if horizontal {
                    WM_MOUSEHWHEEL
                } else {
                    WM_MOUSEWHEEL
                },
                self.held_mask() | ((delta as u16 as usize) << 16),
                point,
            ),
        )
    }
    pub fn send(&mut self, event: Event) -> Result<()> {
        if !matches!(event, Event::Release) {
            self.refresh_desktop()?;
        }
        self.check()?;
        event
            .validate()
            .map_err(|_| anyhow::anyhow!("invalid input"))?;
        match event {
            Event::Key { code, down } => {
                let control = Control::Key(code);
                let repeat = self.held.iter().any(|h| h.control == control);
                let target = self
                    .window
                    .observe_checked_focus()?
                    .focus
                    .context("missing focus")?;
                self.apply(
                    control,
                    down,
                    target,
                    key(code, true, repeat)?,
                    key(code, false, true)?,
                )
            }
            Event::Move { x, y } => {
                let (target, point, _) = self.point(x, y)?;
                self.post(&target, Message(WM_MOUSEMOVE, self.held_mask(), point))
            }
            Event::Button {
                x,
                y,
                button: code,
                down,
            } => {
                let (target, point, _) = self.point(x, y)?;
                let held = self.held_mask();
                self.apply(
                    Control::Button(code),
                    down,
                    target,
                    button(code, true, point, held | mask(code))?,
                    button(code, false, point, held & !mask(code))?,
                )
            }
            Event::Wheel { x, y, dx, dy } => {
                if dy != 0 {
                    self.wheel(x, y, dy, false)?;
                }
                if dx != 0 {
                    self.wheel(x, y, dx, true)?;
                }
                Ok(())
            }
            Event::Pen { .. } => {
                // A pen requires independent child-session isolation evidence.
                // Never translate a pen packet into simulated mouse buttons.
                anyhow::bail!("native pen input is unavailable on the Win32 message endpoint")
            }
            Event::Release => self.release(),
        }
    }
    pub fn current(&self) -> bool {
        if self.held.is_empty() {
            return true;
        }
        self.window.observe_checked_focus().is_ok_and(|f| {
            self.held.iter().all(|h| match h.control {
                Control::Key(_) => f.focus.as_ref() == Some(&h.target),
                Control::Button(_) => f.capture.as_ref().is_none_or(|c| c == &h.target),
            })
        })
    }
    pub fn release(&mut self) -> Result<()> {
        let result = release_all(std::mem::take(&mut self.held), |target, up| {
            self.post(target, up)
        });
        self.retired = true;
        result
    }
}
/// Loss of focus alone is safe. Loss of the original window, process, or
/// child identity forbids even a release to a replacement target.
fn release_all(
    mut held: Vec<Held>,
    mut post: impl FnMut(&ObservedWindow, Message) -> Result<()>,
) -> Result<()> {
    let mut result = Ok(());
    while let Some(h) = held.pop() {
        if let Err(e) = post(&h.target, h.up) {
            result = Err(e)
        }
    }
    result
}

impl Drop for WindowInput {
    fn drop(&mut self) {
        let _ = self.release();
    }
}
impl Endpoint for WindowInput {
    fn recheck_input(&mut self) -> Result<bool, ProviderError> {
        Ok(self.refresh_desktop().is_ok() && self.check().is_ok() && self.current())
    }
    fn deliver(&mut self, event: Event) -> Result<bool, ProviderError> {
        if matches!(event, Event::Pen { .. }) {
            // A pen requires independent child-session isolation evidence.
            // Never translate a pen packet into simulated mouse buttons.
            return Err(ProviderError::Unavailable);
        }
        if self.send(event).is_ok() {
            return Ok(true);
        }
        self.release().map_err(|_| ProviderError::Unavailable)?;
        Ok(false)
    }
    fn close(mut self: Box<Self>) -> Result<(), ProviderError> {
        self.release().map_err(|_| ProviderError::Unavailable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn release_attempts_every_original_recipient_even_after_focus_changes() {
        let target = ObservedWindow {
            handle: 21,
            root: 20,
            pid: 8,
            thread_id: 17,
            enabled: true,
            visible: true,
            iconic: false,
            style: 0,
            ex_style: 0,
            cloaked: 0,
        };
        let items = vec![
            Held {
                control: Control::Key(4),
                target: target.clone(),
                up: key(4, false, true).unwrap(),
            },
            Held {
                control: Control::Button(1),
                target: ObservedWindow {
                    handle: 22,
                    ..target.clone()
                },
                up: button(1, false, 0, 0).unwrap(),
            },
        ];
        let mut attempts = vec![];
        let result = release_all(items, |pin, msg| {
            attempts.push((pin.handle, msg.0));
            ensure!(pin == &target, "window changed");
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(attempts, [(22, WM_LBUTTONUP), (21, WM_KEYUP)]);
    }
    #[test]
    fn child_messages_preserve_signed_coordinates_and_button_release() {
        assert_eq!(packed(-1, -2).unwrap() as u32, 0xfffe_ffff);
        assert!(packed(32768, 0).is_err());
        assert_eq!(button(4, false, 0, 0).unwrap().0, WM_XBUTTONUP);
        assert_eq!(button(5, false, 0, 0).unwrap().1, 2 << 16);
        assert!(button(6, true, 0, 0).is_err());
        assert_eq!(key(4, false, true).unwrap().2 as u32, 0xc01e0001);
        assert!(key(256, true, false).is_err());
    }
}
