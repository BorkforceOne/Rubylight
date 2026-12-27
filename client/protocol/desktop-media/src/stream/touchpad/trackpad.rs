//! macOS: the trackpad's fingers as SDL reports them, touch events of an indirect touch device
//! on the trackpad's surface (0-1), gathered into one frame per pump. The trackpad's click comes
//! as the mouse's left button and rides on the frames.

use std::collections::BTreeMap;

use sdl3_sys::everything::*;

use super::{Event, Frame, RawContact};

/// The trackpad's fingers since the last pump.
#[cfg_attr(
    not(any(target_os = "macos", target_os = "ios", target_os = "tvos")),
    allow(dead_code)
)]
#[derive(Default)]
pub struct Trackpad {
    /// Finger id to its contact.
    fingers: BTreeMap<u64, RawContact>,
    /// SDL finger ids to the small contact ids the host gets.
    ids: BTreeMap<u64, u32>,
    button: bool,
    device: Option<SDL_TouchID>,
    changed: bool,
}

#[cfg_attr(
    not(any(target_os = "macos", target_os = "ios", target_os = "tvos")),
    allow(dead_code)
)]
impl Trackpad {
    pub fn install(_window: *mut SDL_Window) -> Result<Trackpad, String> {
        Ok(Trackpad::default())
    }

    /// Takes a finger event of the trackpad; false for anything else, which goes on as before.
    pub fn finger(&mut self, event: &SDL_Event) -> bool {
        // SAFETY: union members read by event type.
        unsafe {
            let kind = SDL_EventType(event.r#type);
            if !matches!(
                kind,
                SDL_EVENT_FINGER_DOWN
                    | SDL_EVENT_FINGER_MOTION
                    | SDL_EVENT_FINGER_UP
                    | SDL_EVENT_FINGER_CANCELED
            ) {
                return false;
            }
            let finger = event.tfinger;
            if !matches!(
                SDL_GetTouchDeviceType(finger.touchID),
                SDL_TOUCH_DEVICE_INDIRECT_ABSOLUTE | SDL_TOUCH_DEVICE_INDIRECT_RELATIVE
            ) {
                return false;
            }
            self.device = Some(finger.touchID);
            self.touch(kind, finger.fingerID.0, finger.x, finger.y, finger.pressure);
            true
        }
    }

    fn touch(&mut self, kind: SDL_EventType, finger: u64, x: f32, y: f32, pressure: f32) {
        match kind {
            SDL_EVENT_FINGER_UP | SDL_EVENT_FINGER_CANCELED => {
                self.fingers.remove(&finger);
                self.ids.remove(&finger);
            }
            _ => {
                let id = match self.ids.get(&finger) {
                    Some(id) => *id,
                    None => {
                        let Some(id) = (0..32).find(|id| !self.ids.values().any(|v| v == id))
                        else {
                            return;
                        };
                        self.ids.insert(finger, id);
                        id
                    }
                };
                self.fingers.insert(
                    finger,
                    RawContact {
                        pointer_id: id,
                        x,
                        y,
                        pressure: pressure.clamp(0.0, 1.0),
                        touching: true,
                    },
                );
            }
        }
        self.changed = true;
    }

    /// The trackpad's click (the left mouse button while fingers are on it).
    pub fn button(&mut self, down: bool) {
        if self.button != down {
            self.button = down;
            self.changed = true;
        }
    }

    /// Fingers on the trackpad now.
    pub fn fingers(&self) -> usize {
        self.fingers.len()
    }

    pub fn touching(&self) -> bool {
        !self.fingers.is_empty() || self.button
    }

    /// Drops any tracked fingers and click state when touchpad capture is paused (focus loss,
    /// ungrab or Control Center), so missed lift/release events cannot leave
    /// ghost contacts or a stuck click when capture resumes.
    pub fn clear(&mut self) {
        self.fingers.clear();
        self.ids.clear();
        self.button = false;
        self.changed = false;
    }

    pub fn take(&mut self) -> Vec<Event> {
        if !std::mem::take(&mut self.changed) {
            return Vec::new();
        }
        let device = self.device.map_or(1, |id| (id.0 as usize).max(1));
        // SDL does not give the trackpad's size; the host uses a laptop touchpad's.
        vec![Event::Frame(Frame {
            device,
            contacts: Some(self.fingers.values().copied().collect()),
            button: self.button,
            width_mm: 0,
            height_mm: 0,
        })]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_swap_releases_the_tap_and_contacts_without_another_pump() {
        use super::super::{Gesture, Tracker, exclusive::Capture};
        use nightjar_core::input::{packets::touch_event, touchpad::Out};
        use std::{rc::Rc, time::Instant};

        let guard = Rc::new(());
        let mut capture = Capture::default();
        assert!(!capture.set(true, || Some(guard.clone()), |_| false));
        let mut pad = Trackpad::default();
        pad.touch(SDL_EVENT_FINGER_DOWN, 1, 0.1, 0.2, 0.3);
        pad.button(true);
        let Some(Event::Frame(frame)) = pad.take().pop() else {
            panic!("expected a touch")
        };
        let mut tracker = Tracker::default();
        let mut gesture = Gesture::default();
        tracker.frame(frame, Instant::now());
        assert!(tracker.touching());
        // A second finger arrives locally just before the other PC opens its menu.
        pad.touch(SDL_EVENT_FINGER_DOWN, 2, 0.5, 0.6, 0.7);
        let (revoked, outs) =
            capture.release(|_| false, Some(&mut pad), &mut gesture, &mut tracker);
        assert!(!revoked);
        assert_eq!(Rc::strong_count(&guard), 1);
        assert!(!pad.touching() && pad.take().is_empty());
        assert!(!tracker.touching());
        assert!(matches!(
            outs.as_slice(),
            [Out::Contacts { contacts, buttons: 0, .. }]
                if contacts.len() == 1 && contacts[0].event == touch_event::CANCEL
        ));

        // A later refusal must survive the next release without another prompt.
        assert!(capture.set(true, || None, |_| false));
        let (revoked, outs) =
            capture.release(|_| false, Some(&mut pad), &mut gesture, &mut tracker);
        assert!(!revoked && outs.is_empty());
        assert!(!capture.set(true, || panic!("do not reclaim"), |_| false));
    }

    #[test]
    fn fingers_gather_into_one_frame_per_pump() {
        let mut t = Trackpad::default();
        assert!(t.take().is_empty());
        t.touch(SDL_EVENT_FINGER_DOWN, 900, 0.1, 0.2, 0.0);
        t.touch(SDL_EVENT_FINGER_DOWN, 901, 0.5, 0.5, 0.0);
        t.touch(SDL_EVENT_FINGER_MOTION, 900, 0.2, 0.2, 0.0);
        let frames = t.take();
        let [Event::Frame(frame)] = frames.as_slice() else {
            panic!("one frame")
        };
        let contacts = frame.contacts.as_ref().unwrap();
        assert_eq!(
            contacts
                .iter()
                .map(|c| (c.pointer_id, c.x))
                .collect::<Vec<_>>(),
            [(0, 0.2), (1, 0.5)]
        );
        assert!(t.take().is_empty(), "nothing new");
        // The click rides on the frame; a lifted finger frees its id.
        t.button(true);
        t.touch(SDL_EVENT_FINGER_UP, 900, 0.2, 0.2, 0.0);
        t.touch(SDL_EVENT_FINGER_DOWN, 902, 0.9, 0.9, 0.0);
        let frames = t.take();
        let [Event::Frame(frame)] = frames.as_slice() else {
            panic!("one frame")
        };
        assert!(frame.button);
        assert_eq!(
            frame
                .contacts
                .as_ref()
                .unwrap()
                .iter()
                .map(|c| c.pointer_id)
                .collect::<Vec<_>>(),
            [1, 0]
        );
        assert!(t.touching());
    }

    #[test]
    fn clear_drops_ghost_fingers_and_stuck_click_on_focus_loss() {
        let mut t = Trackpad::default();
        t.touch(SDL_EVENT_FINGER_DOWN, 900, 0.2, 0.3, 0.5);
        t.touch(SDL_EVENT_FINGER_DOWN, 901, 0.7, 0.4, 0.5);
        t.button(true);
        assert_eq!(t.take().len(), 1);
        assert!(t.touching());

        // Focus loss / Control Center opens before any FINGER_UP or MOUSE_BUTTON_UP arrives.
        t.clear();
        assert!(!t.touching());
        assert!(t.take().is_empty(), "clear must not emit a stale frame");

        // After refocusing, a single new finger starts fresh at id 0 with button released.
        t.touch(SDL_EVENT_FINGER_DOWN, 999, 0.4, 0.6, 0.2);
        let frames = t.take();
        let [Event::Frame(frame)] = frames.as_slice() else {
            panic!("one frame")
        };
        assert!(!frame.button, "click must not remain stuck after clear");
        let contacts = frame.contacts.as_ref().unwrap();
        assert_eq!(contacts.len(), 1, "ghost fingers must not reappear");
        assert_eq!(contacts[0].pointer_id, 0);
        assert_eq!(contacts[0].x, 0.4);
    }

    #[test]
    fn clear_discards_unpumped_pending_state() {
        let mut t = Trackpad::default();
        t.touch(SDL_EVENT_FINGER_DOWN, 1, 0.5, 0.5, 0.0);
        t.button(true);
        t.clear();
        assert!(!t.touching());
        assert!(t.take().is_empty());
    }
}
