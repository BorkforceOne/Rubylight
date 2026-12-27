//! An opt-in Mac swipe capture lasts only as long as a focused stream holding the mouse.
//! The touchpad source itself exists only after negotiating support for raw contacts.

/// A refused or revoked permission is reported once. Never repeatedly prompt for it.
#[derive(Default)]
pub(super) enum Capture<T> {
    #[default]
    Free,
    Held(T),
    Refused,
}

impl<T> Capture<T> {
    /// The other side of a split can take over the window and its event pump indefinitely.
    /// Retire the tap and discard local and remote contacts before giving up capture.
    pub(super) fn release(
        &mut self,
        disabled: impl FnOnce(&T) -> bool,
        source: Option<&mut super::trackpad::Trackpad>,
        gesture: &mut super::Gesture,
        tracker: &mut super::Tracker,
    ) -> (bool, Vec<nightjar_core::input::touchpad::Out>) {
        let revoked = self.set(false, || None, disabled);
        if let Some(source) = source {
            source.clear();
        }
        (revoked, gesture.cancel(tracker))
    }

    /// Returns true only for the transition to a failed capture. Dropping a guard removes its tap.
    pub(super) fn set(
        &mut self,
        wanted: bool,
        acquire: impl FnOnce() -> Option<T>,
        disabled: impl FnOnce(&T) -> bool,
    ) -> bool {
        match self {
            Self::Refused => return false,
            Self::Held(guard) if disabled(guard) => (),
            _ if !wanted => {
                *self = Self::Free;
                return false;
            }
            Self::Held(_) => return false,
            Self::Free => {
                if let Some(guard) = acquire() {
                    *self = Self::Held(guard);
                    return false;
                }
            }
        }
        *self = Self::Refused;
        true
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::num::NonZeroUsize;

    use sdl3_sys::everything::*;

    unsafe extern "C" {
        fn nj_mac_swipes_start(window: *mut c_void) -> *mut c_void;
        fn nj_mac_swipes_disabled(handle: *mut c_void) -> bool;
        fn nj_mac_swipes_stop(handle: *mut c_void);
    }

    /// The bridge owns a weak window reference. It can retire the tap from any thread.
    pub(crate) struct Tap(NonZeroUsize);

    impl Tap {
        pub(crate) fn acquire(window: *mut SDL_Window) -> Option<Self> {
            // SAFETY: the live streaming window is queried only by the SDL event pump.
            unsafe {
                let cocoa = SDL_GetPointerProperty(
                    SDL_GetWindowProperties(window),
                    SDL_PROP_WINDOW_COCOA_WINDOW_POINTER,
                    std::ptr::null_mut(),
                );
                NonZeroUsize::new(nj_mac_swipes_start(cocoa) as usize).map(Self)
            }
        }

        pub(crate) fn disabled(&self) -> bool {
            // SAFETY: this guard holds the bridge's only external reference until drop.
            unsafe { nj_mac_swipes_disabled(self.0.get() as *mut c_void) }
        }
    }

    impl Drop for Tap {
        fn drop(&mut self) {
            // SAFETY: consumes the reference exactly once, even during stream teardown.
            unsafe { nj_mac_swipes_stop(self.0.get() as *mut c_void) }
        }
    }
}

#[cfg(target_os = "macos")]
pub(super) use mac::Tap;

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Guard<'a>(&'a Cell<u32>);

    impl Drop for Guard<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    #[test]
    fn release_on_focus_loss_menu_and_teardown() {
        let retired = Cell::new(0);
        let mut capture = Capture::default();
        for _ in 0..2 {
            assert!(!capture.set(false, || panic!("never while released"), |_| false));
            assert!(!capture.set(true, || Some(Guard(&retired)), |_| false));
            assert!(!capture.set(true, || panic!("already held"), |_| false));
        }
        assert_eq!(retired.get(), 1);
        drop(capture);
        assert_eq!(retired.get(), 2);
    }

    #[test]
    fn a_denied_or_disabled_tap_stays_off_for_the_stream() {
        for initially_granted in [true, false] {
            let retired = Cell::new(0);
            let mut capture = Capture::default();
            let refused = capture.set(
                true,
                || initially_granted.then(|| Guard(&retired)),
                |_| false,
            );
            assert_eq!(refused, !initially_granted);
            assert_eq!(capture.set(true, || None, |_| true), initially_granted);
            assert_eq!(retired.get(), u32::from(initially_granted));
            for wanted in [false, true] {
                assert!(!capture.set(wanted, || panic!("do not reclaim"), |_| false));
            }
        }
    }
}
