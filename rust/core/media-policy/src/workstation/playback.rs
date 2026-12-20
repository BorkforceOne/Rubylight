//! Original capture times and bounded verification fences for a Workstation
//! process loopback. The PCM queue is 48 kHz end to end. A gap between packets
//! is not elapsed sample time.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub use rubylight_wire::work_audio::BLOCK_EXPIRY;

/// A full Workstation playback verification (child session, worker process,
/// audio endpoint pin, clipboard privacy watch and approved application
/// processes) runs on the verifier side at least this often while playback is
/// active. Never run it on the 5 ms playback pull itself.
pub const PLAYBACK_VERIFY_INTERVAL: Duration = Duration::from_millis(100);

/// Maximum age of the last successful full verification that may fence a
/// released batch. This leaves room for one verifier pass plus scheduler
/// jitter while keeping every release bounded to 250 ms without a full check.
/// An invalidation or any failed/stale check rejects the next batch instead of
/// waiting for this bound.
pub const PLAYBACK_FENCE_BOUND: Duration = Duration::from_millis(250);

struct GateInner<T> {
    origin: Instant,
    // Monotonic invalidation/verification generation. `valid_epoch` is the
    // exact generation that completed a full verification; `verified_ms` is
    // its completion time on the `origin` clock. Invalidation increments the
    // epoch first, so an in-flight verifier's publish cannot revive it.
    epoch: Arc<AtomicU64>,
    valid_epoch: AtomicU64,
    verified_ms: AtomicU64,
    state: Mutex<Option<(u64, T)>>,
}

/// A cheap, thread-safe invalidation handle for watcher callbacks. Handing
/// this to endpoint or privacy notification callbacks fences the very next
/// playback batch without waiting for the bounded verifier tick.
#[derive(Clone)]
pub struct PlaybackInvalidator(Arc<AtomicU64>);

impl PlaybackInvalidator {
    pub fn invalidate(&self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }
}

/// Cheap, cloneable fence between a bounded-period full verifier and the
/// per-batch playback path.
///
/// The verifier must call [`Self::begin_verify`], perform the full pin and
/// route checks, and call [`Self::publish`] only on success. Every revocation,
/// isolation loss, route stop or verification failure must call
/// [`Self::invalidate`] before it releases resources or changes state. A
/// playback batch checks [`Self::is_valid`] (two atomics and a clock read)
/// before reading and again before releasing; it never performs the full
/// verification itself.
pub struct PlaybackGate<T> {
    inner: Arc<GateInner<T>>,
}

impl<T> Clone for PlaybackGate<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> PlaybackGate<T> {
    pub fn new(origin: Instant) -> Self {
        Self {
            inner: Arc::new(GateInner {
                origin,
                epoch: Arc::new(AtomicU64::new(1)),
                valid_epoch: AtomicU64::new(0),
                verified_ms: AtomicU64::new(0),
                state: Mutex::new(None),
            }),
        }
    }

    pub fn invalidator(&self) -> PlaybackInvalidator {
        PlaybackInvalidator(Arc::clone(&self.inner.epoch))
    }

    #[must_use]
    pub fn origin(&self) -> Instant {
        self.inner.origin
    }

    /// Invalidate all outstanding verification before any state or resource
    /// changes. This is cheap and never blocks the caller.
    pub fn invalidate(&self) {
        self.inner.epoch.fetch_add(1, Ordering::AcqRel);
    }

    /// Begin one full verification pass. Only this generation may be
    /// published; any invalidation during the pass makes publish fail.
    #[must_use]
    pub fn begin_verify(&self) -> u64 {
        self.inner.epoch.load(Ordering::Acquire)
    }

    /// The currently fenced generation, or 0 when no verification is fresh.
    #[must_use]
    pub fn valid_epoch(&self) -> u64 {
        let epoch = self.inner.epoch.load(Ordering::Acquire);
        let valid = self.inner.valid_epoch.load(Ordering::Acquire);
        if valid != 0 && valid == epoch {
            valid
        } else {
            0
        }
    }

    #[must_use]
    pub fn is_valid(&self, now: Instant) -> bool {
        self.is_valid_within(now, PLAYBACK_FENCE_BOUND)
    }

    #[must_use]
    pub fn is_valid_within(&self, now: Instant, bound: Duration) -> bool {
        let epoch = self.inner.epoch.load(Ordering::Acquire);
        if epoch == 0 || self.inner.valid_epoch.load(Ordering::Acquire) != epoch {
            return false;
        }
        self.age_within(now, bound)
    }

    fn age_within(&self, now: Instant, bound: Duration) -> bool {
        let verified_ms = self.inner.verified_ms.load(Ordering::Acquire);
        let Some(verified) = self
            .inner
            .origin
            .checked_add(Duration::from_millis(verified_ms))
        else {
            return false;
        };
        now.checked_duration_since(verified)
            .is_some_and(|age| age < bound)
    }

    /// Whether the verifier should run now: the fence is invalid or the last
    /// successful full check is at least `interval` old.
    #[must_use]
    pub fn verify_due(&self, now: Instant, interval: Duration) -> bool {
        let epoch = self.inner.epoch.load(Ordering::Acquire);
        let valid = self.inner.valid_epoch.load(Ordering::Acquire);
        epoch == 0 || valid == 0 || valid != epoch || !self.age_within(now, interval)
    }

    /// Publish a successful full verification from `epoch`. Returns false if
    /// an invalidation occurred during the verification, in which case
    /// nothing is published and the fence stays closed.
    pub fn publish(&self, epoch: u64, value: T, verified_at: Instant) -> bool {
        if epoch == 0 || self.inner.epoch.load(Ordering::Acquire) != epoch {
            return false;
        }
        let Some(ms) = verified_at
            .checked_duration_since(self.inner.origin)
            .and_then(|age| u64::try_from(age.as_millis()).ok())
        else {
            return false;
        };
        let mut state = match self.inner.state.lock() {
            Ok(state) => state,
            Err(poisoned) => poisoned.into_inner(),
        };
        if self.inner.epoch.load(Ordering::Acquire) != epoch {
            return false;
        }
        *state = Some((epoch, value));
        self.inner.verified_ms.store(ms, Ordering::Release);
        if self.inner.epoch.load(Ordering::Acquire) != epoch {
            *state = None;
            return false;
        }
        // Store after installing state and time. A racing invalidation bumps
        // epoch first, so consumers reject even if this store is late.
        self.inner.valid_epoch.store(epoch, Ordering::Release);
        true
    }

    /// Read the verified value only while its exact epoch is still fenced and
    /// its last full check is younger than [`PLAYBACK_FENCE_BOUND`].
    #[must_use]
    pub fn snapshot(&self, now: Instant) -> Option<T>
    where
        T: Clone,
    {
        self.snapshot_within(now, PLAYBACK_FENCE_BOUND)
    }

    #[must_use]
    pub fn snapshot_within(&self, now: Instant, bound: Duration) -> Option<T>
    where
        T: Clone,
    {
        let epoch = self.inner.epoch.load(Ordering::Acquire);
        if epoch == 0 || self.inner.valid_epoch.load(Ordering::Acquire) != epoch {
            return None;
        }
        if !self.age_within(now, bound) {
            return None;
        }
        let state = match self.inner.state.lock() {
            Ok(state) => state,
            Err(poisoned) => poisoned.into_inner(),
        };
        state
            .as_ref()
            .filter(|(state_epoch, _)| *state_epoch == epoch)
            .map(|(_, value)| value.clone())
    }
}

/// Map the device's first-frame timestamp to the worker clock. Sample the
/// local Instant before the corresponding counter so conversion latency can
/// only make a packet older. Never assign a poll time to an undated packet.
pub fn first_frame(observed: Instant, counter_100ns: u64, packet_100ns: u64) -> Option<Instant> {
    if packet_100ns == 0 {
        return None;
    }
    let age = counter_100ns.checked_sub(packet_100ns)?.checked_mul(100)?;
    observed.checked_sub(Duration::from_nanos(age))
}

struct Packet {
    first: Option<Instant>,
    offset: u32,
    frames: u32,
}

/// One small entry per packet still held by the bounded sample queue. A
/// block spanning two packets inherits the earliest contributing timestamp.
#[derive(Default)]
pub struct CaptureTimes {
    packets: VecDeque<Packet>,
    retained: usize,
}

impl CaptureTimes {
    /// Record a packet and the actual queue depth after pushing its samples,
    /// including any samples discarded by the queue's hard limit.
    pub fn push(&mut self, frames: u32, first: Option<Instant>, queued: usize) {
        if frames != 0 {
            self.packets.push_back(Packet {
                first,
                offset: 0,
                frames,
            });
            self.retained += frames as usize;
        }
        self.trim_to(queued);
    }

    /// Match a successful read, accounting for an additional backlog trim
    /// immediately before the read. An invalid timestamp invalidates exactly
    /// the blocks containing its samples, never a later valid packet.
    pub fn read(&mut self, frames: usize, remaining: usize) -> Option<Instant> {
        self.trim_to(remaining.saturating_add(frames));
        self.consume(frames)
    }

    fn trim_to(&mut self, queued: usize) {
        if self.retained < queued {
            // Timing and PCM have diverged. No retained sample can be dated.
            self.packets.clear();
            self.retained = 0;
        } else {
            self.consume(self.retained - queued);
        }
    }

    fn consume(&mut self, mut count: usize) -> Option<Instant> {
        let mut oldest = None;
        let mut dated = true;
        while count != 0 {
            let packet = self.packets.front_mut()?;
            let n = count.min(packet.frames as usize);
            let offset = Duration::from_nanos(u64::from(packet.offset) * 1_000_000_000 / 48_000);
            if let Some(at) = packet.first.and_then(|t| t.checked_add(offset)) {
                oldest = Some(oldest.map_or(at, |prior: Instant| prior.min(at)));
            } else {
                dated = false;
            }
            packet.frames -= n as u32;
            packet.offset += n as u32;
            self.retained -= n;
            count -= n;
            if packet.frames == 0 {
                self.packets.pop_front();
            }
        }
        oldest.filter(|_| dated)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::Resampler;

    #[test]
    fn first_frame_uses_the_device_clock_and_rejects_bad_positions() {
        let now = Instant::now();
        assert_eq!(
            first_frame(now, 1_500_000, 1_000_000),
            Some(now - Duration::from_millis(50))
        );
        assert_eq!(first_frame(now, 3, 0), None);
        assert_eq!(first_frame(now, 3, 4), None);
        assert_eq!(first_frame(now, u64::MAX, 1), None);
    }

    #[test]
    fn split_periods_and_partial_packets_keep_their_own_age() {
        let start = Instant::now();
        let later = start + Duration::from_millis(300);
        let mut times = CaptureTimes::default();
        times.push(480, Some(start), 480);
        assert_eq!(times.read(240, 240), Some(start));
        assert_eq!(times.read(240, 0), Some(start + Duration::from_millis(5)));
        times.push(120, Some(start), 120);
        times.push(360, Some(later), 480);
        assert_eq!(times.read(240, 240), Some(start));
        assert_eq!(
            times.read(240, 0),
            Some(later + Duration::from_micros(2500))
        );
        assert!(times.packets.is_empty());
    }

    #[test]
    fn a_bad_packet_cannot_be_redated_or_poison_later_samples() {
        let now = Instant::now();
        let mut times = CaptureTimes::default();
        times.push(120, Some(now), 120);
        times.push(240, None, 360);
        times.push(360, Some(now), 720);
        assert_eq!(times.read(240, 480), None);
        assert_eq!(times.read(240, 240), None);
        assert_eq!(times.read(240, 0), Some(now + Duration::from_micros(2500)));
        times.push(240, Some(now), 480);
        assert_eq!(times.read(240, 240), None);
        assert_eq!(times.read(240, 0), None);
    }

    #[test]
    fn playback_gate_verifies_on_period_or_invalidation_not_each_read() {
        let t0 = Instant::now();
        let gate = PlaybackGate::new(t0);
        assert!(gate.snapshot(t0).is_none());
        assert!(gate.verify_due(t0, PLAYBACK_VERIFY_INTERVAL));
        assert!(gate.valid_epoch() == 0);

        let epoch = gate.begin_verify();
        assert!(gate.publish(epoch, 7, t0 + Duration::from_millis(5)));
        let at = t0 + Duration::from_millis(10);
        assert!(!gate.verify_due(at, PLAYBACK_VERIFY_INTERVAL));
        assert_eq!(gate.snapshot(at), Some(7));
        // Cheap reads never refresh the verifier timestamp.
        for ms in [20, 50, 103] {
            assert!(!gate.verify_due(t0 + Duration::from_millis(ms), PLAYBACK_VERIFY_INTERVAL));
            assert_eq!(gate.snapshot(t0 + Duration::from_millis(ms)), Some(7));
        }
        // Age is measured from the published full verification time (t0 + 5),
        // so it is due at 105 ms and stale at the 250 ms fence bound.
        assert!(gate.verify_due(t0 + Duration::from_millis(105), PLAYBACK_VERIFY_INTERVAL));
        assert!(gate.snapshot(t0 + Duration::from_millis(254)).is_some());
        assert!(gate.snapshot(t0 + Duration::from_millis(255)).is_none());

        let fresh = gate.begin_verify();
        assert!(gate.publish(fresh, 8, t0 + Duration::from_millis(110)));
        assert_eq!(gate.snapshot(t0 + Duration::from_millis(111)), Some(8));
        // Invalidation fences the very next check without running anything.
        gate.invalidate();
        assert!(!gate.is_valid(t0 + Duration::from_millis(111)));
        assert!(gate.snapshot(t0 + Duration::from_millis(111)).is_none());
        assert!(gate.verify_due(t0 + Duration::from_millis(111), PLAYBACK_VERIFY_INTERVAL));
        assert_eq!(gate.valid_epoch(), 0);

        // A verifier generation invalidated while it ran cannot publish.
        let stale = gate.begin_verify();
        gate.invalidate();
        assert!(!gate.publish(stale, 9, t0 + Duration::from_millis(112)));
        assert!(gate.snapshot(t0 + Duration::from_millis(112)).is_none());
        let current = gate.begin_verify();
        assert!(!gate.publish(current, 10, t0 - Duration::from_millis(1)));
        assert!(gate.snapshot(t0 + Duration::from_millis(112)).is_none());
        assert!(gate.publish(current, 10, t0 + Duration::from_millis(113)));
        assert_eq!(gate.snapshot(t0 + Duration::from_millis(114)), Some(10));
        // Watcher callbacks invalidate through the cheap shared handle.
        let invalidator = gate.invalidator();
        invalidator.invalidate();
        assert!(!gate.is_valid(t0 + Duration::from_millis(114)));
        assert!(gate.snapshot(t0 + Duration::from_millis(114)).is_none());
    }

    #[test]
    fn capture_age_is_preserved_and_expired_blocks_are_not_rebased() {
        let t0 = Instant::now();
        let now = t0 + Duration::from_millis(20);
        let captured = first_frame(now, 200_000, 150_000).unwrap();
        assert_eq!(captured, now - Duration::from_millis(5));
        assert!(now.checked_duration_since(captured).unwrap() < BLOCK_EXPIRY);
        let stale = first_frame(now, 600_000, 100_000).unwrap();
        assert_eq!(stale, now - Duration::from_millis(50));
        assert!(now.checked_duration_since(stale).unwrap() >= BLOCK_EXPIRY);
        // A later read keeps the original age instead of refreshing it.
        let later = now + Duration::from_millis(35);
        assert!(later.checked_duration_since(captured).unwrap() < BLOCK_EXPIRY);
        let too_late = now + Duration::from_millis(50);
        assert!(too_late.checked_duration_since(captured).unwrap() >= BLOCK_EXPIRY);
        assert_eq!(captured, now - Duration::from_millis(5));
    }

    #[test]
    fn long_stall_tracks_real_queue_trims_and_recovers_the_last_new_period() {
        let mut pcm = Resampler::new(48_000, 2).unwrap();
        let mut times = CaptureTimes::default();
        let start = Instant::now();
        for i in 0..50 {
            let at = start + Duration::from_millis(i * 35);
            pcm.push_slice_clamped(&[0.125; 960]);
            times.push(480, Some(at), pcm.queued());
            assert!(times.packets.len() <= 10);
        }
        assert!(pcm.bound(30, 10) > 0);
        let newest = start + Duration::from_millis(49 * 35);
        assert!(pcm.read(240).is_some());
        assert_eq!(times.read(240, pcm.queued()), Some(newest));
        assert!(pcm.read(240).is_some());
        assert_eq!(
            times.read(240, pcm.queued()),
            Some(newest + Duration::from_millis(5))
        );
        assert_eq!(times.retained, 0);
    }
}
