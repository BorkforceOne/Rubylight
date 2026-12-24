//! Lower the shared input batch into native records and deliver it on this stream's devices.
use super::*;

pub(super) fn bounds(r: RECT) -> input_dispatch::Rect {
    input_dispatch::Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

impl Target for &mut Injector {
    type Native = Record;
    type Layout = crate::keylayout::Layout;
    type Driver = Gamepads;
    fn state(&self) -> &InputState {
        &self.input
    }
    fn state_mut(&mut self) -> &mut InputState {
        &mut self.input
    }
    fn klid(layout: &Self::Layout) -> u32 {
        layout.klid()
    }
    fn stream(&self) -> Option<Size> {
        self.stream
    }
    fn rect(&self) -> Option<input_dispatch::Rect> {
        self.rect.map(bounds)
    }
    fn resizing(&self) -> bool {
        self.resizing
    }
    fn mapping(&mut self) -> Option<Mapping> {
        let display = bounds(self.display()?);
        let screen = bounds(
            *self
                .virtual_screen
                .get_or_insert_with(display_rect::virtual_screen),
        );
        Some(Mapping {
            display,
            screen,
            picture: self.picture(),
        })
    }
    fn flush_touch_moves(&mut self) -> Result<()> {
        Injector::flush_touch_moves(self)
    }
    fn pointer_event(&mut self, event: &Event) -> Result<()> {
        match *event {
            Event::Touch {
                event,
                id,
                x,
                y,
                pressure,
                major,
                minor,
                rotation,
            } => self.touch(event, id, x, y, pressure, major, minor, rotation),
            Event::Pen {
                event,
                tool,
                buttons,
                x,
                y,
                pressure,
                rotation,
                tilt,
                roll,
            } => self.pen(event, tool, buttons, x, y, pressure, rotation, tilt, roll),
            Event::Touchpad {
                buttons,
                width_mm,
                height_mm,
                ref contacts,
                contacts_len,
                ..
            } => {
                self.touchpad_packet(
                    buttons,
                    width_mm,
                    height_mm,
                    &contacts[..usize::from(contacts_len)],
                );
                Ok(())
            }
            _ => unreachable!("pointer events only"),
        }
    }

    fn qpc() -> i64 {
        (crate::os_helpers::qpc_ms() * 1000.) as i64
    }
    fn record(record: Record) -> Record {
        record
    }
    fn scancode(key: u16, layout: Option<&Self::Layout>) -> u16 {
        u16::from(
            layout
                .and_then(|layout| layout.scancode(key))
                .or_else(|| crate::keylayout::SCANCODES.get(usize::from(key)).copied())
                .unwrap_or_default(),
        )
    }
    fn moved_to(&mut self, x: i32, y: i32) {
        self.absolute_at = Some(POINT { x, y });
    }
    fn click_at(&self) -> Option<[i32; 2]> {
        Injector::click_at(self).map(|p| [p.x, p.y])
    }
    fn virtual_keyboard_ready(&self) -> bool {
        !cfg!(test)
    }
    fn key_route(input: &Record) -> Option<KeyboardRoute> {
        // Only keys mapped to an evdev keyboard have native auto-repeat.
        match *input {
            Record::Key { code, extended, .. } => {
                device::evdev_key(code, extended).map(|_| KeyboardRoute::Native)
            }
            _ => None,
        }
    }
    fn release_devices(&mut self, _keys_down: bool, keep: &mut impl FnMut(&str, Result<()>)) {
        keep("touch contacts", self.cancel_touches());
        keep("pen", self.pen.cancel());
        if let Some(pad) = &mut self.touchpad {
            keep("touchpad", pad.release());
        }
    }
    fn delivery(
        &self,
        inputs: &[Record],
        _: &[MouseRoute],
        _: Option<MouseRoute>,
    ) -> (usize, Option<String>) {
        if let Some(devices) = &self.devices {
            let (sent, result) = devices.inject(inputs);
            return (
                sent,
                result
                    .err()
                    .map(|error| format!("Linux input injection failed: {error:#}")),
            );
        }
        #[cfg(test)]
        let sent = (self.inject)(inputs);
        #[cfg(not(test))]
        let sent = 0;
        (
            sent,
            (sent < inputs.len())
                .then(|| "Linux input injection failed: no keyboard or mouse available".into()),
        )
    }
}
