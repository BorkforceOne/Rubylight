//! Touch contacts, a pen and a touchpad as uinput devices.
use super::uinput::{Axis, Description, Device, EV_ABS, EV_KEY, Emit, Report, SYN};
use super::*;
use butterpollo_input_policy::virtual_hid::Contact;
use std::sync::{Arc, Mutex, OnceLock};

const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const ABS_PRESSURE: u16 = 0x18;
const ABS_DISTANCE: u16 = 0x19;
const ABS_TILT_X: u16 = 0x1a;
const ABS_TILT_Y: u16 = 0x1b;
const ABS_Z: u16 = 2;
const ABS_MT_SLOT: u16 = 0x2f;
const ABS_MT_TOUCH_MAJOR: u16 = 0x30;
const ABS_MT_TOUCH_MINOR: u16 = 0x31;
const ABS_MT_ORIENTATION: u16 = 0x34;
const ABS_MT_POSITION_X: u16 = 0x35;
const ABS_MT_POSITION_Y: u16 = 0x36;
const ABS_MT_TRACKING_ID: u16 = 0x39;
const ABS_MT_PRESSURE: u16 = 0x3a;
const BTN_LEFT: u16 = 0x110;
const BTN_TOOL_PEN: u16 = 0x140;
const BTN_TOOL_RUBBER: u16 = 0x141;
const BTN_TOOL_FINGER: u16 = 0x145;
const BTN_TOOL_QUINTTAP: u16 = 0x148;
const BTN_TOUCH: u16 = 0x14a;
const BTN_STYLUS: u16 = 0x14b;
const BTN_STYLUS2: u16 = 0x14c;
const BTN_TOOL_DOUBLETAP: u16 = 0x14d;
const PROP_POINTER: u16 = 0;
const PROP_DIRECT: u16 = 1;
const PROP_BUTTONPAD: u16 = 2;
const RANGE: i32 = 65535;
const CONTACTS: usize = 32;

fn axis(maximum: i32) -> Axis {
    Axis {
        maximum,
        ..Default::default()
    }
}
/// The desktop's area that a touch screen's or tablet's surface covers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Place {
    Desktop,
    /// The display the device was put on.
    Output,
}

/// Has the desktop put `device` on `output`, where it can be told to.
fn place(device: &Device, output: &str) -> Place {
    if rubylight_linux_desktop::outputs().is_ok_and(|outputs| outputs.len() <= 1) {
        return Place::Output;
    }
    let Some(node) = device.event_node() else {
        return Place::Desktop;
    };
    // KWin lists devices by event node; it needs a moment to open a new one.
    let kwin = crate::dbus::session().is_ok_and(|bus| {
        crate::dbus::running(&bus, "org.kde.KWin")
            && (0..20).any(|attempt| {
                if attempt > 0 {
                    std::thread::sleep(Duration::from_millis(10));
                }
                let path = format!("/org/kde/KWin/InputDevice/{node}");
                bus.call_method(
                    Some("org.kde.KWin"),
                    path.as_str(),
                    Some("org.freedesktop.DBus.Properties"),
                    "Set",
                    &(
                        "org.kde.KWin.InputDevice",
                        "outputName",
                        zbus::zvariant::Value::from(output),
                    ),
                )
                .is_ok()
            })
    });
    if kwin { Place::Output } else { Place::Desktop }
}

/// What a contact lands on: the streamed display or window, the display that is on or that the
/// window is on, and the whole desktop.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Surface {
    pub(super) rect: RECT,
    pub(super) display: RECT,
    pub(super) desktop: RECT,
}
impl Surface {
    /// The stream position on the axes of a device at `place`.
    fn axes(&self, place: Place, (x, y): (f32, f32)) -> (i32, i32) {
        let (x, y) = (f64::from(x.clamp(0., 1.)), f64::from(y.clamp(0., 1.)));
        let covers = match place {
            Place::Desktop => self.desktop,
            Place::Output => self.display,
        };
        if covers == self.rect {
            return ((x * f64::from(RANGE)) as i32, (y * f64::from(RANGE)) as i32);
        }
        let scale = |from: i32, to: i32, first: i32, last: i32, at: f64| {
            let at = f64::from(from) + at * f64::from((to - from - 1).max(0));
            let span = f64::from((last - first).max(1));
            let axis = (at + 0.5 - f64::from(first)) / span * f64::from(RANGE);
            // A window can reach beyond the display.
            (axis as i32).clamp(0, RANGE)
        };
        (
            scale(
                self.rect.left,
                self.rect.right,
                covers.left,
                covers.right,
                x,
            ),
            scale(
                self.rect.top,
                self.rect.bottom,
                covers.top,
                covers.bottom,
                y,
            ),
        )
    }
}

/// Borrow the output on every move. Only a change of output needs an owned name.
fn contact_output<'a>(window: &'a Option<(String, RECT)>, output: &'a str) -> &'a str {
    window.as_ref().map_or(output, |(name, _)| name)
}

/// At most one outstanding KWin call per device. A move replaces any queued
/// target. The input thread never takes a lock while reporting on the same output.
#[derive(Default)]
struct Placement {
    current: Option<Arc<Target>>,
    pending: Arc<Mutex<Option<Arc<Target>>>>,
}

struct Target {
    output: String,
    result: OnceLock<Place>,
}

impl Placement {
    fn on(&mut self, device: &Arc<Device>, output: &str) -> Place {
        if let Some(target) = &self.current
            && target.output == output
        {
            return target.result.get().copied().unwrap_or(Place::Desktop);
        }
        let device = Arc::downgrade(device);
        self.request(output, move |name| {
            device.upgrade().map_or(Place::Desktop, |d| place(&d, name))
        });
        Place::Desktop
    }

    fn request(&mut self, output: &str, resolve: impl Fn(&str) -> Place + Send + 'static) {
        let target = Arc::new(Target {
            output: output.to_owned(),
            result: OnceLock::new(),
        });
        self.current = Some(target.clone());
        let pending = self.pending.clone();
        if pending.lock().unwrap().replace(target.clone()).is_some() {
            return;
        }
        if let Err(error) = std::thread::Builder::new()
            .name("place-input".into())
            .spawn(move || {
                let mut active = target;
                loop {
                    // Keep the device alive during Set so its event number cannot be reused.
                    let _ = active.result.set(resolve(&active.output));
                    let mut next = pending.lock().unwrap();
                    if next.as_ref().is_some_and(|new| Arc::ptr_eq(new, &active)) {
                        *next = None;
                        break;
                    }
                    active = next.as_ref().unwrap().clone();
                }
            })
        {
            *self.pending.lock().unwrap() = None;
            tracing::warn!(%error, "could not place the input device");
        }
    }

    #[cfg(test)]
    fn ready(output: &str, place: Place) -> Self {
        Self {
            current: Some(Arc::new(Target {
                output: output.to_owned(),
                result: OnceLock::from(place),
            })),
            ..Self::default()
        }
    }
}

/// The slots of a multitouch device by client contact.
#[derive(Default)]
struct Slots {
    /// Client contact and kernel tracking ID, released together.
    ids: [Option<(u32, u16)>; CONTACTS],
    next: u16,
}
impl Slots {
    fn find(&self, id: u32) -> Option<usize> {
        self.ids
            .iter()
            .position(|slot| slot.is_some_and(|(client, _)| client == id))
    }
    fn take(&mut self, id: u32, limit: usize, out: &mut Report) -> Option<usize> {
        let slot = self.ids[..limit].iter().position(Option::is_none)?;
        // A finger can stay down while the 16-bit kernel tracking IDs wrap.
        self.next = self.next.wrapping_add(1);
        while self.ids[..limit]
            .iter()
            .flatten()
            .any(|&(_, tracking)| tracking == self.next)
        {
            self.next = self.next.wrapping_add(1);
        }
        self.ids[slot] = Some((id, self.next));
        out.extend([
            Emit(EV_ABS, ABS_MT_SLOT, slot as i32),
            Emit(EV_ABS, ABS_MT_TRACKING_ID, i32::from(self.next)),
        ]);
        Some(slot)
    }
    fn free(&mut self, slot: usize, out: &mut Report) {
        self.ids[slot] = None;
        out.extend([
            Emit(EV_ABS, ABS_MT_SLOT, slot as i32),
            Emit(EV_ABS, ABS_MT_TRACKING_ID, -1),
        ]);
    }
    fn count(&self) -> usize {
        self.ids.iter().flatten().count()
    }
}

#[derive(Default)]
pub(super) struct Touch {
    device: Option<Arc<Device>>,
    /// The output the device was put on, and how that went.
    place: Placement,
    slots: Slots,
    /// The pass's moves not written yet: one report carries every finger's latest place.
    moves: Report,
}
impl Touch {
    #[cfg(test)]
    pub(super) fn recording(output: &str) -> Self {
        Self {
            device: Some(Arc::new(Device::test_file(tempfile::tempfile().unwrap()))),
            place: Placement::ready(output, Place::Output),
            ..Default::default()
        }
    }

    fn create() -> Result<Device> {
        Device::create(Description {
            name: "Rubylight Touch",
            id: None,
            phys: None,
            keys: &mut std::iter::once(BTN_TOUCH),
            relative: &[],
            axes: &[
                (ABS_X, axis(RANGE)),
                (ABS_Y, axis(RANGE)),
                (ABS_MT_SLOT, axis(CONTACTS as i32 - 1)),
                (ABS_MT_TOUCH_MAJOR, axis(RANGE)),
                (ABS_MT_TOUCH_MINOR, axis(RANGE)),
                (
                    ABS_MT_ORIENTATION,
                    Axis {
                        minimum: -90,
                        maximum: 90,
                        ..Default::default()
                    },
                ),
                (ABS_MT_POSITION_X, axis(RANGE)),
                (ABS_MT_POSITION_Y, axis(RANGE)),
                (ABS_MT_TRACKING_ID, axis(0xffff)),
                (ABS_MT_PRESSURE, axis(1024)),
            ],
            properties: &[PROP_DIRECT],
            force_feedback: false,
            leds: &[],
        })
    }
    /// Plugs the device before the first contact, which the desktop would otherwise miss: it
    /// needs a moment to open a new device.
    pub(super) fn prepare(&mut self, output: &str) -> Result<()> {
        let device = Arc::new(Self::create()?);
        self.place.on(&device, output);
        self.device = Some(device);
        Ok(())
    }
    fn write(&mut self, events: &mut Report) -> Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        events.push(SYN);
        let sent = self
            .device
            .as_ref()
            .context("touch screen is unavailable")?
            .emit(events);
        if sent.is_err() {
            // Dropping the device lifts every contact. Its replacement starts with
            // empty slots even if the refused frame was a move or a release.
            *self = Self::default();
        }
        sent
    }
}

/// The one pen, between its frames.
#[derive(Default)]
pub(super) struct Pen {
    device: Option<Arc<Device>>,
    place: Placement,
    /// The tool in range.
    tool: Option<u16>,
    down: bool,
}
impl Pen {
    fn create() -> Result<Device> {
        // libinput takes a tablet only with a physical size; 100 units a millimetre is a
        // surface of 65 cm, whose shape follows the display it is on.
        let place = Axis {
            maximum: RANGE,
            resolution: 100,
            ..Default::default()
        };
        let tilt = Axis {
            minimum: -90,
            maximum: 90,
            resolution: 57,
            ..Default::default()
        };
        Device::create(Description {
            name: "Rubylight Pen",
            id: None,
            phys: None,
            keys: &mut [
                BTN_TOOL_PEN,
                BTN_TOOL_RUBBER,
                BTN_TOUCH,
                BTN_STYLUS,
                BTN_STYLUS2,
            ]
            .into_iter(),
            relative: &[],
            axes: &[
                (ABS_X, place),
                (ABS_Y, place),
                (
                    ABS_Z,
                    Axis {
                        minimum: -180,
                        maximum: 179,
                        ..Default::default()
                    },
                ),
                (ABS_PRESSURE, axis(4095)),
                (ABS_DISTANCE, axis(1024)),
                (ABS_TILT_X, tilt),
                (ABS_TILT_Y, tilt),
            ],
            properties: &[PROP_DIRECT],
            force_feedback: false,
            leds: &[],
        })
    }
    pub(super) fn prepare(&mut self, output: &str) -> Result<()> {
        let device = Arc::new(Self::create()?);
        self.place.on(&device, output);
        self.device = Some(device);
        Ok(())
    }
    /// Lifts the pen and takes it out of range.
    pub(super) fn cancel(&mut self) -> Result<()> {
        let Some(tool) = self.tool.take() else {
            return Ok(());
        };
        self.down = false;
        let Some(device) = &self.device else {
            return Ok(());
        };
        let sent = device.emit(&[
            Emit(EV_KEY, BTN_TOUCH, 0),
            Emit(EV_ABS, ABS_PRESSURE, 0),
            Emit(EV_KEY, BTN_STYLUS, 0),
            Emit(EV_KEY, BTN_STYLUS2, 0),
            Emit(EV_KEY, tool, 0),
            SYN,
        ]);
        if sent.is_err() {
            *self = Self::default();
        }
        sent
    }
}
/// Positive evdev tilt is right and down. This inverts Nightjar's atan2(-x, y), as in
/// LizardByte Sunshine's inputtino_pen.cpp (GPL-3.0, LizardByte and contributors).
fn tilt_axes(tilt: u8, rotation: u16) -> Option<(i32, i32)> {
    if tilt == u8::MAX || rotation == u16::MAX {
        return None;
    }
    let angle = f64::from(rotation).to_radians();
    let tilt = f64::from(tilt.min(90)).to_radians();
    let up = tilt.cos().max(0.);
    let along = |side: f64| (side * tilt.sin()).atan2(up).to_degrees().round() as i32;
    Some((along((-angle).sin()), along((-angle).cos())))
}

/// A client's touchpad, as large as it says.
pub(super) struct Touchpad {
    device: Device,
    size: (u16, u16),
    slots: Slots,
    button: bool,
}
impl Touchpad {
    const LIMIT: usize = 5;
    fn create((width, height): (u16, u16)) -> Result<Self> {
        const RESOLUTION: i32 = 40;
        let place = |millimetres: u16| Axis {
            maximum: i32::from(millimetres.clamp(20, 500)) * RESOLUTION,
            resolution: RESOLUTION,
            ..Default::default()
        };
        let device = Device::create(Description {
            name: "Rubylight Touchpad",
            id: None,
            phys: None,
            keys: &mut [
                BTN_LEFT,
                BTN_TOOL_FINGER,
                BTN_TOOL_QUINTTAP,
                BTN_TOUCH,
                BTN_TOOL_DOUBLETAP,
                BTN_TOOL_DOUBLETAP + 1,
                BTN_TOOL_DOUBLETAP + 2,
            ]
            .into_iter(),
            relative: &[],
            axes: &[
                (ABS_X, place(width)),
                (ABS_Y, place(height)),
                (ABS_MT_SLOT, axis(Self::LIMIT as i32 - 1)),
                (ABS_MT_POSITION_X, place(width)),
                (ABS_MT_POSITION_Y, place(height)),
                (ABS_MT_TRACKING_ID, axis(0xffff)),
            ],
            properties: &[PROP_POINTER, PROP_BUTTONPAD],
            force_feedback: false,
            leds: &[],
        })?;
        Ok(Self {
            device,
            size: (width, height),
            slots: Slots::default(),
            button: false,
        })
    }
    /// The tool keys that say how many fingers touch, `before` and now.
    fn fingers(before: usize, now: usize, out: &mut Report) {
        if before == now {
            return;
        }
        let tool = |count| match count {
            1 => Some(BTN_TOOL_FINGER),
            2 => Some(BTN_TOOL_DOUBLETAP),
            3 => Some(BTN_TOOL_DOUBLETAP + 1),
            4 => Some(BTN_TOOL_DOUBLETAP + 2),
            5.. => Some(BTN_TOOL_QUINTTAP),
            _ => None,
        };
        if (before == 0) != (now == 0) {
            out.insert(0, Emit(EV_KEY, BTN_TOUCH, i32::from(now > 0)));
        }
        if let Some(tool) = tool(before) {
            out.push(Emit(EV_KEY, tool, 0));
        }
        if let Some(tool) = tool(now) {
            out.push(Emit(EV_KEY, tool, 1));
        }
    }
    fn apply(&mut self, buttons: u8, contacts: &[Contact]) -> Result<()> {
        let mut out = Report::new();
        let before = self.slots.count();
        let place = |at: f32, millimetres: u16| {
            (at.clamp(0., 1.) * f32::from(millimetres.clamp(20, 500)) * 40.) as i32
        };
        for contact in contacts {
            let slot = self.slots.find(contact.id);
            match contact.event {
                1 | 3 => {
                    let slot = match slot {
                        Some(slot) => {
                            out.push(Emit(EV_ABS, ABS_MT_SLOT, slot as i32));
                            slot
                        }
                        None => match self.slots.take(contact.id, Self::LIMIT, &mut out) {
                            Some(slot) => slot,
                            None => continue,
                        },
                    };
                    let (x, y) = (place(contact.x, self.size.0), place(contact.y, self.size.1));
                    out.extend([
                        Emit(EV_ABS, ABS_MT_POSITION_X, x),
                        Emit(EV_ABS, ABS_MT_POSITION_Y, y),
                    ]);
                    if slot == 0 {
                        out.extend([Emit(EV_ABS, ABS_X, x), Emit(EV_ABS, ABS_Y, y)]);
                    }
                }
                2 | 4 | 6 => {
                    if let Some(slot) = slot {
                        self.slots.free(slot, &mut out);
                    }
                }
                7 => {
                    for slot in 0..Self::LIMIT {
                        if self.slots.ids[slot].is_some() {
                            self.slots.free(slot, &mut out);
                        }
                    }
                }
                _ => {}
            }
        }
        Self::fingers(before, self.slots.count(), &mut out);
        let button = buttons & 1 != 0;
        if button != std::mem::replace(&mut self.button, button) {
            out.push(Emit(EV_KEY, BTN_LEFT, i32::from(button)));
        }
        if out.is_empty() {
            return Ok(());
        }
        out.push(SYN);
        self.device.emit(&out)
    }
    pub(super) fn release(&mut self) -> Result<()> {
        let all = Contact {
            event: 7,
            id: 0,
            x: 0.,
            y: 0.,
        };
        self.apply(0, &[all])
    }
}

impl Injector {
    fn contact_tap(&mut self, event: u8, surface: &Surface, x: f32, y: f32, alone: bool) {
        let (rect, screen) = (surface.rect, surface.desktop);
        if !alone || !matches!(event, 1 | 2) {
            self.input.tap.cancel();
            return;
        }
        let (x, y) = self.on_display(x, y);
        let at = POINT {
            x: rect.left - screen.left + (x * (rect.right - rect.left - 1) as f32).round() as i32,
            y: rect.top - screen.top + (y * (rect.bottom - rect.top - 1) as f32).round() as i32,
        };
        self.tell_contact(event, at, alone);
    }
    fn surface(&mut self) -> Option<Surface> {
        if self.game.is_some() || gamescope::reserved() {
            return None;
        }
        let rect = self.display()?;
        let desktop = *self
            .virtual_screen
            .get_or_insert_with(display_rect::virtual_screen);
        Some(Surface {
            rect,
            display: self
                .window_on
                .as_ref()
                .map_or(rect, |(_, display)| *display),
            desktop,
        })
    }
    pub(super) fn flush_touch_moves(&mut self) -> Result<()> {
        if self.touch.moves.is_empty() {
            return Ok(());
        }
        let mut moves = std::mem::take(&mut self.touch.moves);
        let sent = self.touch.write(&mut moves);
        moves.clear();
        self.touch.moves = moves;
        sent
    }
    pub(super) fn cancel_touches(&mut self) -> Result<()> {
        self.input.tap.cancel();
        self.touch.moves.clear();
        let mut out = Report::new();
        for slot in 0..CONTACTS {
            if self.touch.slots.ids[slot].is_some() {
                self.touch.slots.free(slot, &mut out);
            }
        }
        if out.is_empty() {
            return Ok(());
        }
        out.insert(0, Emit(EV_KEY, BTN_TOUCH, 0));
        self.touch.write(&mut out)
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn touch(
        &mut self,
        event: u8,
        id: u32,
        x: f32,
        y: f32,
        pressure: f32,
        major: f32,
        minor: f32,
        rotation: u16,
    ) -> Result<()> {
        if event == 7 {
            return self.cancel_touches();
        }
        let known = self.touch.slots.find(id);
        if known.is_none() && event != 1 {
            // Touch screens report no hover.
            return Ok(());
        }
        let Some(surface) = self.surface() else {
            return Ok(());
        };
        if self.touch.device.is_none() {
            self.touch
                .prepare(contact_output(&self.window_on, &self.output))?;
        }
        let device = self.touch.device.as_ref().expect("created above");
        let place = self
            .touch
            .place
            .on(device, contact_output(&self.window_on, &self.output));
        let mut out = Report::new();
        if matches!(event, 2 | 4 | 6) {
            let Some(slot) = known else { return Ok(()) };
            self.touch.slots.free(slot, &mut out);
            let last = self.touch.slots.count() == 0;
            if last {
                out.insert(0, Emit(EV_KEY, BTN_TOUCH, 0));
            }
            self.touch.write(&mut out)?;
            self.contact_tap(event, &surface, x, y, last);
            return Ok(());
        }
        let first = self.touch.slots.count() == 0;
        let slot = match known {
            Some(slot) => {
                out.push(Emit(EV_ABS, ABS_MT_SLOT, slot as i32));
                slot
            }
            None => match self.touch.slots.take(id, CONTACTS, &mut out) {
                Some(slot) => slot,
                None => bail!("touch pointer limit reached"),
            },
        };
        let (px, py) = surface.axes(place, self.on_display(x, y));
        out.extend([
            Emit(EV_ABS, ABS_MT_POSITION_X, px),
            Emit(EV_ABS, ABS_MT_POSITION_Y, py),
        ]);
        let pressure = if pressure > 0. {
            (pressure.clamp(0., 1.) * 1024.) as i32
        } else {
            512
        };
        out.push(Emit(EV_ABS, ABS_MT_PRESSURE, pressure.max(1)));
        if major > 0. || minor > 0. {
            let size = |value: f32| {
                if value.is_nan() {
                    0
                } else {
                    (value.clamp(0., 1.) * RANGE as f32) as i32
                }
            };
            out.extend([
                Emit(EV_ABS, ABS_MT_TOUCH_MAJOR, size(major.max(minor))),
                Emit(EV_ABS, ABS_MT_TOUCH_MINOR, size(minor.min(major))),
            ]);
        }
        if rotation != u16::MAX {
            let half = i32::from(rotation % 180);
            let turned = if half > 90 { half - 180 } else { half };
            out.push(Emit(EV_ABS, ABS_MT_ORIENTATION, turned));
        }
        if slot == 0 {
            out.extend([Emit(EV_ABS, ABS_X, px), Emit(EV_ABS, ABS_Y, py)]);
        }
        if event == 3 {
            self.touch.moves.append(&mut out);
            return Ok(());
        }
        if first {
            out.insert(0, Emit(EV_KEY, BTN_TOUCH, 1));
        }
        self.touch.write(&mut out)?;
        self.contact_tap(event, &surface, x, y, first);
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn pen(
        &mut self,
        event: u8,
        tool: u8,
        buttons: u8,
        x: f32,
        y: f32,
        pressure: f32,
        rotation: u16,
        tilt: u8,
        roll: u16,
    ) -> Result<()> {
        if matches!(event, 4 | 6 | 7) {
            self.input.tap.cancel();
            return self.pen.cancel();
        }
        if self.pen.tool.is_none() && !matches!(event, 0 | 1) {
            return Ok(());
        }
        let Some(surface) = self.surface() else {
            return Ok(());
        };
        if self.pen.device.is_none() {
            self.pen
                .prepare(contact_output(&self.window_on, &self.output))?;
        }
        let mut out = Report::new();
        let key = if tool == 2 {
            BTN_TOOL_RUBBER
        } else {
            BTN_TOOL_PEN
        };
        if self.pen.tool.is_some_and(|held| held != key) {
            // The eraser end takes over: one tool leaves before the other comes.
            self.pen.cancel()?;
        }
        if self.pen.tool.replace(key).is_none() {
            out.push(Emit(EV_KEY, key, 1));
        }
        let down = match event {
            0 | 2 => false,
            1 | 3 => true,
            _ => self.pen.down,
        };
        let device = self.pen.device.as_ref().expect("created above");
        let place = self
            .pen
            .place
            .on(device, contact_output(&self.window_on, &self.output));
        if event != 5 {
            let (px, py) = surface.axes(place, self.on_display(x, y));
            out.extend([Emit(EV_ABS, ABS_X, px), Emit(EV_ABS, ABS_Y, py)]);
            let pressed = if !down {
                0
            } else if pressure > 0. {
                ((pressure.clamp(0., 1.) * 4095.) as i32).max(1)
            } else {
                2048
            };
            out.push(Emit(EV_ABS, ABS_PRESSURE, pressed));
            // A hovering client sends its distance in place of the pressure.
            let distance = if down {
                0
            } else {
                ((pressure.clamp(0., 1.) * 1024.) as i32).max(1)
            };
            out.push(Emit(EV_ABS, ABS_DISTANCE, distance));
            if let Some((tilt_x, tilt_y)) = tilt_axes(tilt, rotation) {
                out.extend([
                    Emit(EV_ABS, ABS_TILT_X, tilt_x),
                    Emit(EV_ABS, ABS_TILT_Y, tilt_y),
                ]);
            }
            if roll != u16::MAX {
                out.push(Emit(EV_ABS, ABS_Z, i32::from(roll % 360) - 180));
            }
        }
        if down != std::mem::replace(&mut self.pen.down, down) {
            out.insert(0, Emit(EV_KEY, BTN_TOUCH, i32::from(down)));
        }
        // 1 primary, 2 secondary, 4 tertiary.
        out.extend([
            Emit(EV_KEY, BTN_STYLUS, i32::from(buttons & 1 != 0)),
            Emit(EV_KEY, BTN_STYLUS2, i32::from(buttons & 6 != 0)),
            SYN,
        ]);
        let result = self.pen.device.as_ref().expect("created above").emit(&out);
        if result.is_err() {
            self.pen = Pen::default();
        } else if !matches!(event, 3 | 5) {
            self.contact_tap(event, &surface, x, y, self.touch.slots.count() == 0);
        }
        result
    }
    pub(super) fn touchpad_packet(
        &mut self,
        buttons: u8,
        width_mm: u16,
        height_mm: u16,
        contacts: &[Contact],
    ) {
        if self.game.is_some()
            || gamescope::reserved()
            || self.touchpad_refused
            || !self.input.policy.native_touchpad
        {
            return;
        }
        let size = (width_mm, height_mm);
        if self.touchpad.as_ref().is_none_or(|pad| pad.size != size) {
            self.touchpad = None;
            match Touchpad::create(size) {
                Ok(pad) => {
                    tracing::info!(width_mm, height_mm, "virtual touchpad plugged");
                    self.input.warnings.clear("touchpad");
                    self.touchpad = Some(pad);
                }
                Err(error) => {
                    self.touchpad_refused = true;
                    self.input.warnings.set(
                        "touchpad",
                        format!("The client's touchpad cannot be used: {error:#}"),
                    );
                    return;
                }
            }
        }
        if let Some(pad) = &mut self.touchpad
            && let Err(error) = pad.apply(buttons, contacts)
        {
            self.input.warnings.set(
                "touchpad",
                format!("Touchpad report failed ({error:#}). Reconnecting the virtual touchpad."),
            );
            self.touchpad = None;
        }
    }
}

#[cfg(test)]
impl Injector {
    /// Replaces the touch screen and the pen, which the desktop has put at `place` for `display`.
    pub(super) fn record_contacts(
        &mut self,
        display: &str,
        place: Place,
    ) -> [super::uinput::Recorded; 2] {
        let ((touch, touched), (pen, drawn)) = (Device::recording(), Device::recording());
        self.touch = Touch {
            device: Some(Arc::new(touch)),
            place: Placement::ready(display, place),
            ..Default::default()
        };
        self.pen = Pen {
            device: Some(Arc::new(pen)),
            place: Placement::ready(display, place),
            ..Default::default()
        };
        [touched, drawn]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_placement_never_holds_input_or_overwrites_a_newer_target() {
        let mut placement = Placement::default();
        let device = Arc::new(Device::test_file(tempfile::tempfile().unwrap()));
        let (sent, received) = std::sync::mpsc::channel();
        let (resume, wait) = std::sync::mpsc::channel();
        placement.request("left", move |output| {
            sent.send(output.to_owned()).unwrap();
            if output == "left" {
                wait.recv_timeout(Duration::from_secs(2)).unwrap();
            }
            Place::Output
        });
        assert_eq!(received.recv().unwrap(), "left");
        assert_eq!(placement.on(&device, "left"), Place::Desktop);
        assert_eq!(placement.on(&device, "middle"), Place::Desktop);
        assert_eq!(placement.on(&device, "right"), Place::Desktop);
        resume.send(()).unwrap();
        assert_eq!(received.recv().unwrap(), "right");
        assert_eq!(placement.current.unwrap().result.wait(), &Place::Output);
    }

    #[test]
    fn contacts_map_onto_the_streams_display() {
        let desktop = RECT {
            left: 0,
            top: 0,
            right: 3840,
            bottom: 1080,
        };
        let right = RECT {
            left: 1920,
            ..desktop
        };
        let surface = Surface {
            rect: right,
            display: right,
            desktop,
        };
        let (x, y) = surface.axes(Place::Desktop, (0., 0.5));
        assert!((x - RANGE / 2).abs() < 20 && (y - RANGE / 2).abs() < 40);
        assert_eq!(surface.axes(Place::Output, (1., 0.)), (RANGE, 0));
    }
    #[test]
    fn tilt_is_split_by_its_direction() {
        assert_eq!(tilt_axes(u8::MAX, 0), None);
        assert_eq!(tilt_axes(0, 90), Some((0, 0)));
        assert_eq!(tilt_axes(45, 0), Some((0, 45)));
        assert_eq!(tilt_axes(45, 90), Some((-45, 0)));
        assert_eq!(tilt_axes(45, 180), Some((0, -45)));
        assert_eq!(tilt_axes(45, 270), Some((45, 0)));
    }
    #[test]
    fn contact_output_borrows_the_window_display_or_stream_output() {
        let output = String::from("DP-1");
        assert!(std::ptr::eq(
            contact_output(&None, &output),
            output.as_str()
        ));
        let window = Some((String::from("DP-2"), RECT::default()));
        assert!(std::ptr::eq(
            contact_output(&window, &output),
            window.as_ref().unwrap().0.as_str()
        ));
    }
    #[test]
    fn tracking_wrap_skips_held_contacts_but_reuses_released_ids() {
        let mut slots = Slots {
            next: u16::MAX,
            ..Default::default()
        };
        let mut out = Report::new();
        assert_eq!(slots.take(7, 2, &mut out), Some(0));
        assert_eq!(out.last().unwrap().2, 0);
        slots.next = u16::MAX;
        assert_eq!(slots.take(8, 2, &mut out), Some(1));
        assert_eq!(out.last().unwrap().2, 1);
        slots.free(0, &mut out);
        slots.next = u16::MAX;
        assert_eq!(slots.take(9, 2, &mut out), Some(0));
        assert_eq!(out.last().unwrap().2, 0);
    }
    #[test]
    fn slots_are_reused() {
        let mut slots = Slots::default();
        let mut out = Report::new();
        assert_eq!(slots.take(7, 2, &mut out), Some(0));
        assert_eq!(slots.take(9, 2, &mut out), Some(1));
        assert_eq!(slots.take(11, 2, &mut out), None);
        slots.free(0, &mut out);
        assert_eq!(slots.take(11, 2, &mut out), Some(0));
        assert_eq!(slots.count(), 2);
    }
}
