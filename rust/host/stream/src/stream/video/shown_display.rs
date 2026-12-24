//! Which virtual display a stream shows, so that an encoder that stopped counts against the copies
//! of that display and of no other (`butterpollo_media_policy::display_swap_chain::Ledger`).

use std::sync::atomic::{AtomicU64, Ordering};

type Report = Box<dyn Fn(u64) + Send + Sync>;

/// Followed by the stream's thread, and read by the stall watch's when the card hangs.
pub(in crate::stream) struct ShownDisplay {
    /// 0 while the pictures come from no display driver: a monitor, or another capture.
    registration: AtomicU64,
    stopped: Report,
}

impl Default for ShownDisplay {
    fn default() -> Self {
        Self::new(crate::win_bridge::report_encoder_stopped)
    }
}

impl ShownDisplay {
    /// `stopped` hears of a display whose stream's encoder stopped.
    pub(in crate::stream) fn new(stopped: impl Fn(u64) + Send + Sync + 'static) -> Self {
        Self {
            registration: AtomicU64::new(0),
            stopped: Box::new(stopped),
        }
    }
    /// The stream shows a picture that the display `registration`'s driver copied, or another one.
    pub(in crate::stream) fn follow(&self, registration: Option<u64>) {
        self.registration
            .store(registration.unwrap_or(0), Ordering::Relaxed);
    }
    /// The stream's encoder stopped for good, or its card answers nothing.
    pub(in crate::stream) fn encoder_stopped(&self) {
        let registration = self.registration.load(Ordering::Relaxed);
        if registration != 0 {
            (self.stopped)(registration);
        }
    }
}
