//! Whether a game runs steadily at a half, a third or a quarter of the stream's rate.

use std::time::{Duration, Instant};

/// The rhythm of a game's pictures, in whole stream periods.
///
/// A client that shows one picture per refresh keeps one or two waiting. A
/// steady game with a picture every second period lets that queue run dry each
/// time, so nothing evens out a picture that comes a little late or early. The
/// pictures between, sent again on the stream's beat (`StillRefresh`), keep the
/// queue filled as a game at the full rate does.
///
/// That only helps while the game's pictures come a whole number of periods
/// apart on average. At 24, 40, 45 or 50 fps on 60, or while the rate swings,
/// a repeat would take the place of a new picture.
///
/// A display a little slower than the stream (59.94 Hz for 60 fps) shows fewer
/// pictures than arrive. With no gap left in them the queue would fill, and
/// everything would be shown later and later. So one repeat is left out every
/// [`Self::DRAIN`] periods: on an empty queue nobody sees that, the picture
/// before is the same one, and a filled one gets shorter by one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SteadyGame {
    period: Duration,
    /// The latest distances between new pictures, in order from `next`.
    apart: [Duration; Self::LOOK],
    next: usize,
    known: usize,
    latest: Option<Instant>,
    every: Option<u32>,
    /// Stream periods of the steady game since the last repeat left out, and
    /// whether the latest picture gets one repeat fewer.
    filled: u32,
    drains: bool,
}
impl SteadyGame {
    /// Distances looked at: 0.4 s of a 30 fps game.
    const LOOK: usize = 12;
    /// The most stream periods from one picture to the next.
    const MOST: u32 = 4;
    /// How far the mean may be from a whole number of periods, in hundredths of
    /// a period, for a game to count as steady and to go on doing so. An uneven
    /// game that keeps its average stays within them.
    const START: u32 = 6;
    const STAY: u32 = 15;
    /// One distance may be further off than this, in hundredths of a period,
    /// and doesn't count then: a single picture the game dropped or showed late.
    /// With a second one the game isn't steady.
    const FAR: u32 = 75;
    /// 2.5 seconds of a 60 fps stream: a display at 59.92 Hz falls behind by a
    /// picture in 12.
    const DRAIN: u32 = 150;

    pub fn new(period: Duration) -> Self {
        Self {
            period: period.max(Duration::from_micros(1)),
            apart: [Duration::ZERO; Self::LOOK],
            next: 0,
            known: 0,
            latest: None,
            every: None,
            filled: 0,
            drains: false,
        }
    }
    /// A new picture went to the encoder at `at`.
    pub fn picture(&mut self, at: Instant) {
        let Some(latest) = self.latest.replace(at) else {
            return;
        };
        self.apart[self.next] = at.saturating_duration_since(latest);
        self.next = (self.next + 1) % Self::LOOK;
        self.known = (self.known + 1).min(Self::LOOK);
        self.every = self.rhythm();
        self.filled += self.every.unwrap_or(0);
        self.drains = self.filled >= Self::DRAIN;
        if self.drains {
            self.filled = 0;
        }
    }
    fn rhythm(&self) -> Option<u32> {
        if self.known < Self::LOOK {
            return None;
        }
        let mut apart = self.apart;
        apart.sort_unstable();
        let middle = apart[Self::LOOK / 2];
        let every = (2..=Self::MOST).min_by_key(|every| middle.abs_diff(self.period * *every))?;
        let whole = self.period * every;
        let part = |hundredths: u32| self.period * hundredths / 100;
        let (mut sum, mut near) = (Duration::ZERO, 0);
        for apart in apart {
            if apart.abs_diff(whole) <= part(Self::FAR) {
                sum += apart;
                near += 1;
            }
        }
        let off = if self.every == Some(every) {
            Self::STAY
        } else {
            Self::START
        };
        (near + 1 >= Self::LOOK as u32 && (sum / near).abs_diff(whole) <= part(off))
            .then_some(every)
    }
    /// When the latest picture is sent again as of `now`, while the game is
    /// steady: at the next of the stream periods from it to where the next new
    /// one belongs, whose own place stays free, now and then one fewer. `sent`
    /// is when a picture last went to the encoder, new or not. A turn the loop
    /// missed by more than half a period is left out: a repeat then would be in
    /// the next new one's way.
    pub fn repeat(&self, now: Instant, sent: Instant) -> Option<Instant> {
        let latest = self.latest?;
        let every = self.every?;
        // In half periods, rounded down; long past all turns is all the same.
        let halves = |at: Instant| {
            let passed = at.saturating_duration_since(latest).as_nanos() * 2;
            (passed / self.period.as_nanos()).min(u128::from(4 * Self::MOST)) as u32
        };
        let turn = (halves(sent).div_ceil(2) + 1).max(halves(now).div_ceil(2));
        (turn < every - u32::from(self.drains)).then(|| latest + self.period * turn)
    }
}
