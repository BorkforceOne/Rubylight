//! What a stream over Wi-Fi of unknown speed remembers of its pace: after a loss, the pace to
//! return to, and for the next stream to this device, the pace the link carried.

use std::time::{Duration, Instant};

/// A loss with none before it for this long came alone. Twice as long after each quick return,
/// up to eight times: where the pace itself causes the loss, returning sooner must not lose more.
const ALONE_FOR: Duration = Duration::from_secs(60);
/// Losses closer than this keep coming.
const RECURS_WITHIN: Duration = Duration::from_secs(20);
/// Samples with loss no further apart than this belong to one loss, which lasts at most
/// [`LONGEST_EVENT`].
const SAME_EVENT: Duration = Duration::from_secs(2);
const LONGEST_EVENT: Duration = Duration::from_secs(3);
/// Clean time after a lone loss before the pace returns, and the time each step is watched.
pub(super) const RETURN_HOLD: Duration = Duration::from_secs(3);
pub(super) const RETURN_SETTLE: Duration = Duration::from_secs(1);
/// The hold before an ordinary recovery step. Losses that keep coming double it up to
/// [`LONGEST_HOLD`]; the first that does not ends that.
pub(super) const SHORTEST_HOLD: Duration = Duration::from_secs(8);
const LONGEST_HOLD: Duration = Duration::from_secs(60);
/// How long a pace must hold without loss before it says what the link carries.
const PROVEN_AFTER: Duration = Duration::from_secs(10);

/// What the link of this stream carried, for the next stream to the same device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CarriedPace {
    /// The latest confirmed pace after ten busy seconds without loss.
    pub bps: Option<u64>,
    /// It was as fast as this stream's bitrate allows, so the link may carry more.
    pub at_ceiling: bool,
    /// Start-up lost packets at a pace no faster than the remembered one.
    pub start_failed: bool,
}

#[derive(Default)]
pub(super) struct WifiPace {
    /// The first picture of this step, while a startup retry is still possible.
    pub(super) first_picture: Option<u32>,
    /// The first and the latest sample of the last loss.
    event: Option<(Instant, Instant)>,
    /// The pace before the last loss; zero once there is nothing to return to.
    target: u64,
    /// That loss came alone.
    quick: bool,
    /// Quick returns so far, those before a long quiet time left out.
    returns: u32,
    /// Heavy losses in a row that kept coming.
    repeats: u32,
    /// The hold those losses ask for; zero for none.
    pub(super) hold: Duration,
    /// The pace an earlier stream's link carried, until this one loses a packet; zero for none.
    pub(super) known: u64,
    /// The latest start-up step within that pace, until it has been watched as long as any.
    pub(super) hurried: Option<Instant>,
    pub(super) carried: CarriedPace,
}

impl WifiPace {
    /// The pace to return to in large steps, while `current` is below it.
    pub(super) fn target(&self, current: u64, ceiling: u64) -> Option<u64> {
        (self.quick && self.below_target(current, ceiling)).then_some(self.target.min(ceiling))
    }

    /// Whether the link carried a faster pace than `current` until the last loss.
    pub(super) fn below_target(&self, current: u64, ceiling: u64) -> bool {
        current < self.target.min(ceiling)
    }

    /// Packets were lost at the confirmed pace `old`; `heavy` when it was more than error
    /// correction is there for, at a pace that could be slower.
    pub(super) fn lost(&mut self, now: Instant, old: u64, ceiling: u64, heavy: bool) {
        self.carried.bps = None;
        self.known = 0;
        let same = self
            .event
            .filter(|(_, latest)| now.saturating_duration_since(*latest) <= SAME_EVENT);
        if let Some((began, _)) = same {
            self.event = Some((began, now));
            if now.saturating_duration_since(began) > LONGEST_EVENT {
                self.quick = false;
            }
            return;
        }
        let quiet = self
            .event
            .map(|(_, latest)| now.saturating_duration_since(latest));
        self.event = Some((now, now));
        let alone_for = ALONE_FOR * (1u32 << self.returns.min(3));
        if quiet.is_none_or(|quiet| quiet >= alone_for) {
            let long = quiet.is_some_and(|quiet| quiet >= alone_for * 2);
            self.returns = if long { 1 } else { self.returns + 1 };
            self.target = old;
            self.quick = true;
            self.repeats = 0;
            self.hold = Duration::ZERO;
            return;
        }
        if old >= ceiling {
            self.target = old;
        }
        self.quick = false;
        if quiet.is_some_and(|quiet| quiet >= RECURS_WITHIN) {
            self.repeats = 0;
            self.hold = Duration::ZERO;
            return;
        }
        self.repeats += u32::from(heavy);
        // The second loss waits as long as before; only a third in a row waits longer.
        if heavy && self.repeats > 1 {
            self.hold = (self.hold * 2).clamp(SHORTEST_HOLD * 2, LONGEST_HOLD);
        }
    }

    /// As [`Self::lost`], but few enough packets that error correction covers them.
    pub(super) fn lost_little(&mut self, now: Instant, old: u64, ceiling: u64) {
        self.lost(now, old, ceiling, false);
        if !self.quick {
            self.target = 0;
        }
    }

    /// Only the first picture lost in startup gets an ordinary retry. Repeated
    /// failures at the same edge must still back off, even if FEC covered them.
    pub(super) fn can_retry(&self) -> bool {
        self.event.is_none() && self.first_picture.is_some()
    }

    /// A faster pace lost packets before it was confirmed: it is not the link's. The slower
    /// one from before the step still is.
    pub(super) fn step_failed(&mut self, at: Option<Instant>) {
        self.event = at.map(|at| (at, at)).or(self.event);
        self.target = 0;
        self.known = 0;
        self.hurried = None;
    }

    /// Start-up lost packets at a pace the earlier stream's link carried.
    pub(super) fn known_pace_failed(&mut self) {
        self.carried.start_failed = true;
        self.known = 0;
    }

    /// The pace from before no longer describes the link: a standing queue lowered it, or the
    /// route changed.
    pub(super) fn forget(&mut self) {
        self.target = 0;
        self.known = 0;
        self.hurried = None;
        self.carried.bps = None;
    }

    /// Busy, without loss or queue since `clean`, and `current` is confirmed.
    pub(super) fn held(&mut self, now: Instant, clean: Instant, current: u64, ceiling: u64) {
        if now.saturating_duration_since(clean) >= PROVEN_AFTER {
            self.carried.bps = Some(current);
            self.carried.at_ceiling = current >= ceiling;
        }
    }
}
