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
/// That only helps a game whose pictures lie on one beat. At 24, 40, 45 or 50
/// fps on 60 a repeat would take the place of a new picture. And a game that
/// runs unevenly around 30 fps means each picture for as long as it takes: from
/// a filled queue each would be shown for two refreshes, and later. Both get
/// their pictures once, as they come. An emulator that holds 30 fps, with
/// pictures some milliseconds early or late, made each for an even beat, and
/// two refreshes are right for it.
///
/// More pictures than the display shows would fill the queue, and everything
/// would be shown later and later. A 30.3 fps game with a repeat for each
/// picture makes 60.6 a second, a 59.94 Hz display shows a little less than 60,
/// and a few pictures that come early in a row do it too. So the pictures sent
/// are counted against the time ([`Self::ahead`]), and once they are a whole
/// one ahead, a repeat is left out: on an empty queue nobody sees that, the
/// picture before is the same one, and a filled one gets shorter by one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SteadyGame {
    period: Duration,
    /// The latest distances between new pictures, in order from `next`.
    apart: [Duration; Self::LOOK],
    next: usize,
    known: usize,
    latest: Option<Instant>,
    every: Option<u32>,
    /// How long a display with one picture per stream period would take to show
    /// what was sent and not left out, beyond the time that passed; and whether
    /// the latest picture gets one repeat fewer for it.
    ahead: Duration,
    drains: bool,
}
impl SteadyGame {
    /// Distances looked at: a second of a 30 fps game. Over fewer, an uneven
    /// game passes for a steady one now and then.
    const LOOK: usize = 30;
    /// The most stream periods from one picture to the next.
    const MOST: f64 = 4.;
    /// With stream periods below this, from 90 fps on, a game at half the rate
    /// goes out once: on a Windows laptop with 60 fps in 120 the repeats cost
    /// 3.6 ms of delay, and that they made it more even was not proven.
    const HALF: Duration = Duration::from_millis(12);
    /// How far the mean distance may be from a whole number of periods, in
    /// periods, for a game to count as steady and to go on doing so.
    const START: f64 = 0.06;
    const STAY: f64 = 0.15;
    /// A distance further off than this is a stray: two of them are a picture
    /// the game showed a refresh late, and the next one, on time again. With a
    /// third one among those looked at the game isn't steady. In the mean each
    /// counts as one period off at most.
    const FAR: f64 = 0.9;
    const STRAYS: usize = 2;
    /// A game on a beat follows a late picture with a short distance, so its
    /// pictures stray from the beat less than the distances between them
    /// differ, also at the refreshes of any PC display. One that runs unevenly
    /// wanders off. Pictures that are early or late independently of each other
    /// come to half of what their distances do; this is the most, in squares.
    const ROOM: f64 = 0.8;
    /// Within this, in periods, any game is on its beat.
    const CLOSE: f64 = 0.15;
    /// The display is taken to be slower than the stream by one part in this
    /// many, which leaves out a repeat every 2.5 seconds at 60 fps. At 59.92 Hz
    /// it falls behind by one picture every 12 seconds.
    const SLOWER: u32 = 150;

    pub fn new(period: Duration) -> Self {
        Self {
            period: period.max(Duration::from_micros(1)),
            apart: [Duration::ZERO; Self::LOOK],
            next: 0,
            known: 0,
            latest: None,
            every: None,
            ahead: Duration::ZERO,
            drains: false,
        }
    }
    /// A new picture went to the encoder at `at`.
    pub fn picture(&mut self, at: Instant) {
        let Some(latest) = self.latest.replace(at) else {
            return;
        };
        let apart = at.saturating_duration_since(latest);
        self.apart[self.next] = apart;
        self.next = (self.next + 1) % Self::LOOK;
        self.known = (self.known + 1).min(Self::LOOK);
        self.every = self.rhythm();
        let shown = apart - apart / Self::SLOWER;
        self.ahead = self.every.map_or(Duration::ZERO, |every| {
            (self.ahead + self.period * every).saturating_sub(shown)
        });
        self.drains = self.ahead >= self.period;
        if self.drains {
            self.ahead -= self.period;
        }
    }
    fn rhythm(&self) -> Option<u32> {
        if self.known < Self::LOOK {
            return None;
        }
        let period = self.period.as_secs_f64();
        // In periods, oldest first.
        let apart: [f64; Self::LOOK] = std::array::from_fn(|n| {
            self.apart[(self.next + n) % Self::LOOK].as_secs_f64() / period
        });
        let mut sorted = apart;
        sorted.sort_unstable_by(f64::total_cmp);
        let every = sorted[Self::LOOK / 2].round().clamp(2., Self::MOST);
        if every == 2. && self.period < Self::HALF {
            return None;
        }
        let off = apart.map(|apart| apart - every);
        let mean = |values: [f64; Self::LOOK]| values.iter().sum::<f64>() / Self::LOOK as f64;
        let limit = if self.every == Some(every as u32) {
            Self::STAY
        } else {
            Self::START
        };
        if off.iter().filter(|off| off.abs() > Self::FAR).count() > Self::STRAYS
            || mean(off.map(|off| off.clamp(-1., 1.))).abs() > limit
        {
            return None;
        }
        // Where the pictures lie on the beat of their own rate. A stray, whole
        // periods late or missing, moves only by what it misses that by.
        let off = off.map(|off| {
            if off.abs() > Self::FAR {
                off - off.round()
            } else {
                off
            }
        });
        let spread = |values: [f64; Self::LOOK]| {
            let middle = mean(values);
            mean(values.map(|value| (value - middle).powi(2)))
        };
        // The beat is the line that fits all pictures best. One through the
        // first and the last would tilt with every one of them that is off.
        let from_middle = |n: usize| n as f64 - (Self::LOOK - 1) as f64 / 2.;
        let squares: f64 = (0..Self::LOOK).map(|n| from_middle(n).powi(2)).sum();
        let mut at = 0.;
        let places = off.map(|off| {
            at += off;
            at
        });
        let tilt = (0..Self::LOOK)
            .map(|n| from_middle(n) * places[n])
            .sum::<f64>()
            / squares;
        let beat = std::array::from_fn(|n| places[n] - tilt * from_middle(n));
        (spread(beat) <= (Self::ROOM * spread(off)).max(Self::CLOSE.powi(2)))
            .then_some(every as u32)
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
            (passed / self.period.as_nanos()).min(4 * Self::MOST as u128) as u32
        };
        let turn = (halves(sent).div_ceil(2) + 1).max(halves(now).div_ceil(2));
        (turn < every - u32::from(self.drains)).then(|| latest + self.period * turn)
    }
}
