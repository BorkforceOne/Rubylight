//! Motion cover beside Frame Warp ([`CoverHost`]): the worker measures the moves on the
//! thumbnails it has anyway, and each frame's message is made as its number is assigned, so it
//! leaves before the picture does. Its locks are held for a few copies only.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use butterpollo_media_policy::frame_warp::cover::CoverHost;
use rubylight_protocol::motion_cover::{Request, Step};

use super::{FrameWarpState, lock};

/// Messages kept for the control loop; older ones go (each repeats the moves before it).
const OUTBOX: usize = 8;

/// The stream's picture, and where the capture sits in it.
type Picture = ((u16, u16), (u16, u16, u16, u16));

#[derive(Default)]
pub(super) struct Cover {
    /// Mirrors the last request.
    on: AtomicBool,
    host: Mutex<CoverHost>,
    picture: Mutex<Picture>,
    outbox: Mutex<VecDeque<Vec<u8>>>,
}

impl Cover {
    pub(super) fn on(&self) -> bool {
        self.on.load(Ordering::Acquire)
    }

    pub(super) fn set_picture(&self, picture: (u16, u16), content: (u16, u16, u16, u16)) {
        *lock(&self.picture) = (picture, content);
    }

    /// The worker measured `step` from the capture at `t0_us` to the one at `t1_us`.
    pub(super) fn measured(&self, (t0_us, t1_us): (u64, u64), step: Step) {
        let (picture, content) = *lock(&self.picture);
        lock(&self.host).on_step((t0_us, t1_us), step, picture, content);
    }

    /// Frame `frame` goes out showing the capture of `capture_us`. Whether there is a message.
    pub(super) fn tag(&self, frame: u32, capture_us: u64) -> bool {
        let Some(message) = lock(&self.host).on_frame(frame, capture_us) else {
            return false;
        };
        let mut outbox = lock(&self.outbox);
        if outbox.len() == OUTBOX {
            outbox.pop_front();
        }
        outbox.push_back(message);
        true
    }

    pub(super) fn take(&self) -> Vec<Vec<u8>> {
        lock(&self.outbox).drain(..).collect()
    }
}

impl FrameWarpState {
    /// Whether a client asked for the picture's moves and has not turned them off.
    pub fn cover_enabled(&self) -> bool {
        self.cover.on()
    }

    /// Whether the captures are measured at all: for Frame Warp, for motion cover or for both.
    pub fn measures(&self) -> bool {
        self.enabled() || self.cover.on()
    }

    /// A client's request (0x5559). Whether motion cover is now on, or `None` for a malformed
    /// one, which changes nothing.
    pub fn on_cover_request(&self, payload: &[u8]) -> Option<bool> {
        let enabled = Request::decode(payload)?.enabled;
        if self.cover.on.swap(enabled, Ordering::AcqRel) != enabled {
            *lock(&self.cover.host) = CoverHost::default();
            lock(&self.cover.outbox).clear();
        }
        // While neither runs, the control loop takes nothing and so never clears a wake's mark.
        self.woken.store(false, Ordering::Release);
        Some(enabled)
    }
}
