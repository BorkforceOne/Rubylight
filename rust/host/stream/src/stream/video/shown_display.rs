//! Which virtual display a stream shows, so that a lost card and an encoder that stopped count
//! against the copies of that display and of no other
//! (`butterpollo_media_policy::display_swap_chain::Ledger`).

use butterpollo_media_policy::display_swap_chain::Event;
use std::sync::atomic::{AtomicU64, Ordering};

type Report = Box<dyn Fn(u64, Event) + Send + Sync>;

/// Followed by the stream's thread, and read by the stall watch's when the card hangs.
pub(in crate::stream) struct ShownDisplay {
    /// 0 while the pictures come from no display driver: a monitor, or another capture.
    registration: AtomicU64,
    to: Report,
}

impl Default for ShownDisplay {
    fn default() -> Self {
        Self::new(crate::win_bridge::report_display)
    }
}

impl ShownDisplay {
    /// `to` hears what the stream saw of the display.
    pub(in crate::stream) fn new(to: impl Fn(u64, Event) + Send + Sync + 'static) -> Self {
        Self {
            registration: AtomicU64::new(0),
            to: Box::new(to),
        }
    }
    /// The stream shows a picture that the display `registration`'s driver copied, or another one.
    pub(in crate::stream) fn follow(&self, registration: Option<u64>) {
        self.registration
            .store(registration.unwrap_or(0), Ordering::Relaxed);
    }
    pub(in crate::stream) fn report(&self, event: Event) {
        let registration = self.registration.load(Ordering::Relaxed);
        if registration != 0 {
            (self.to)(registration, event);
        }
    }
}
