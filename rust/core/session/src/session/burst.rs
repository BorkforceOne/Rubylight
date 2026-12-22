//! The session's raised parity while a burst of loss lasts
//! ([`butterpollo_media_policy::burst_parity`]): on for a stream whose error correction is the
//! host's, whose client reports what it could not rebuild and whose encoder takes a new rate
//! without a keyframe. While the keyframe-loss guard still watches a fast send pace, nothing is
//! raised: the pace may be the cause. [`Session::fec_percent`] stays the ordinary share throughout, which is
//! what pacing and the bitrate controllers budget with.
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

use butterpollo_media_policy::burst_parity::{self, Average, BurstParity};
use rubylight_wire::fec_status::Status;

use super::Session;

#[derive(Default)]
pub(super) struct Burst {
    parity: Mutex<BurstParity>,
    /// The stream may raise its parity ([`Session::configure_host_adaptive_fec`]).
    on: AtomicBool,
    /// The encoder takes a new rate without a keyframe ([`Session::set_rate_in_place`]).
    in_place: AtomicBool,
    /// Mirrors the raise, 0 for none, for the paths that send and encode.
    raised: AtomicU32,
    pictures: Mutex<Average>,
}

impl<P, A> Session<P, A> {
    /// Whether a burst of loss raises the parity now.
    pub fn fec_raised(&self) -> bool {
        self.raised_fec_percent().is_some()
    }

    fn raised_fec_percent(&self) -> Option<usize> {
        match self.burst.raised.load(Ordering::Acquire) {
            0 => None,
            percent => Some(percent as usize),
        }
    }

    /// Whether the encoder in use takes a new rate without a keyframe. One that does not would
    /// answer a raise with two of them, so its stream never raises.
    pub fn set_rate_in_place(&self, in_place: bool) {
        if self.burst.in_place.swap(in_place, Ordering::AcqRel) && !in_place {
            self.clear_burst();
        }
    }

    pub(super) fn configure_burst(&self, on: bool) {
        self.burst.on.store(on, Ordering::Release);
        self.clear_burst();
    }

    fn clear_burst(&self) {
        let mut parity = self.burst.parity.lock().unwrap();
        *parity = BurstParity::default();
        self.burst.raised.store(0, Ordering::Release);
    }

    /// The client could not rebuild this block, and the network lost it.
    pub(super) fn burst_lost(&self, status: &Status, now: Instant) {
        let lost_share = burst_parity::lost_share(status);
        let ordinary = self.fec_percent();
        let mut parity = self.burst.parity.lock().unwrap();
        // Asked under the lock, which whoever turns one of them off takes next to end a raise.
        if !self.burst.on.load(Ordering::Acquire) || !self.burst.in_place.load(Ordering::Acquire) {
            return;
        }
        parity.on_lost(ordinary, lost_share, now);
        self.publish_burst(&parity, ordinary);
    }

    /// Whether this rebuilt block would have been lost with the ordinary parity. It keeps the
    /// raise on, and the caller counts it as the loss it would have been.
    pub(super) fn burst_saved(&self, status: &Status, reordered: f32, now: Instant) -> bool {
        if !self.fec_raised() || !burst_parity::needed_raise(status, self.fec_percent(), reordered)
        {
            return false;
        }
        self.burst.parity.lock().unwrap().on_saved(now);
        true
    }

    pub(super) fn tick_burst(&self, now: Instant) {
        if !self.fec_raised() {
            return;
        }
        let mut parity = self.burst.parity.lock().unwrap();
        if parity.tick(now) {
            self.publish_burst(&parity, self.fec_percent());
        }
    }

    fn publish_burst(&self, parity: &BurstParity, ordinary: usize) {
        let raised = parity.percent().map_or(0, |percent| percent as u32);
        if self.burst.raised.swap(raised, Ordering::AcqRel) != raised {
            tracing::info!(
                client = %self.launch.client.name,
                ordinary_percent = ordinary,
                raised_percent = raised,
                "error correction for a burst of loss"
            );
        }
    }

    /// The encoder's rate, `kbps` without a raise: what the raised parity takes comes off it.
    pub(super) fn burst_encoder_kbps(&self, kbps: u32) -> u32 {
        match self.raised_fec_percent() {
            Some(raised) => burst_parity::encoder_kbps(kbps, self.fec_percent(), raised),
            None => kbps,
        }
    }

    /// The parity of a picture of `payload_bytes` that has the `ordinary` share without a raise:
    /// what fits the size recent pictures had on the wire, or two average ones for a repair.
    pub(super) fn burst_fec_percent(
        &self,
        ordinary: usize,
        recovery: bool,
        payload_bytes: usize,
    ) -> usize {
        let Some(raised) = self.raised_fec_percent() else {
            return ordinary;
        };
        let minimum = self.config.min_fec;
        let limit = if recovery {
            let average = self.fec_shards(self.typical_frame_bytes());
            burst_parity::REPAIR_PICTURES
                * burst_parity::picture_packets(average, self.fec_percent(), minimum)
        } else {
            self.burst.pictures.lock().unwrap().packets()
        };
        let shards = self.fec_shards(payload_bytes);
        burst_parity::picture_percent(ordinary, raised, shards, minimum, limit)
    }

    /// A picture the sender sent, or is about to: `packets` with its parity.
    pub(super) fn note_picture_packets(&self, wire_frame: u32, packets: usize) {
        if self.burst.on.load(Ordering::Acquire) {
            self.burst
                .pictures
                .lock()
                .unwrap()
                .note(wire_frame, packets);
        }
    }
}
