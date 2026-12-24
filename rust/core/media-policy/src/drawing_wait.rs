//! How long the graphics card still draws a picture after a stream has taken it.
//!
//! Windows and the display driver hand a virtual display's picture over as soon as its drawing is
//! queued. The conversion and the encoder take it at once and wait for the card, so the wait is
//! part of the encoding time in every statistic (`encode_*`, `stage_encode_hw_ms`), though the
//! encoder has nothing to do meanwhile. On a card without a game it is a few milliseconds at
//! most. Beside a game that fills the card, Windows' own drawing waits in line behind the game's.
//!
//! This module measures that wait apart, for four pictures a second (the ones
//! `display_copy_times` times), and says when so many of them wait long that the card must be
//! full. Usually a game does that; a small card can be full without one, at a high resolution.
//! The log also has the encoding time without the mean wait ([`Drawing::encoding_ms`]), so that a
//! slow copy never reads as a slow encoder. No other figure changes. A monitor's capture has no such times.

use serde::Serialize;
use std::{
    collections::VecDeque,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

/// When the card had drawn a picture, set by the thread that waits for it.
pub type Drawn = Arc<OnceLock<Instant>>;

/// A wait that only a full card explains. In the recordings of 24 December (Radeon RX 7900 XT and
/// 780M, 1080p to 4K HDR) no picture beside an idle card waited 6 ms, and 11 to 89 of 100 beside a
/// full one waited longer than 8.
pub const LONG: Duration = Duration::from_millis(8);
/// The card counts as full while this many of 100 pictures waited [`LONG`], and until fewer than
/// [`CLEAR_PERCENT`] do.
const FULL_PERCENT: usize = 10;
const CLEAR_PERCENT: usize = 5;
/// The verdict covers this many windows of 5 s, as the stutter report's last 30 seconds do, so a
/// level that loads is no verdict.
const WINDOWS: usize = 6;
/// Fewer pictures than this in them (a still screen) say nothing about the card.
const FEWEST: usize = 60;
/// A picture that is not drawn after this long is in no figure.
const PATIENCE: Duration = Duration::from_secs(1);

/// The waits of one window, and what the last [`WINDOWS`] say about the card.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Drawing {
    pub pictures: usize,
    pub p50_us: u32,
    pub p95_us: u32,
    pub max_us: u32,
    /// Only for the log.
    #[serde(skip)]
    pub mean_us: u32,
    /// The graphics card has no time to spare.
    pub card_full: bool,
}

impl Drawing {
    /// The mean time a picture's encoding took without the wait: from when the stream took it until
    /// it was encoded (`mean_ms` of `frames`), less the mean wait of the timed ones. `None` when no
    /// picture was encoded.
    pub fn encoding_ms(&self, mean_ms: f64, frames: u64) -> Option<f64> {
        (frames > 0).then(|| (mean_ms - f64::from(self.mean_us) / 1000.).max(0.))
    }
}

/// One stream's waits.
#[derive(Debug, Default)]
pub struct DrawingWait {
    /// Pictures the stream took, until it is known when they were drawn.
    taken: Vec<(Instant, Drawn)>,
    /// The waits of the last windows in microseconds, the newest last.
    windows: VecDeque<Vec<u32>>,
    card_full: bool,
}

impl DrawingWait {
    /// The stream took a picture at `at`.
    pub fn take(&mut self, at: Instant, drawn: &Drawn) {
        self.taken.push((at, drawn.clone()));
    }

    /// Ends a window: its figures (`None` without a timed picture), and whether the card became
    /// full (`Some(true)`) or has time again (`Some(false)`).
    pub fn window(&mut self, now: Instant) -> (Option<Drawing>, Option<bool>) {
        let mut waits = Vec::new();
        self.taken.retain(|(taken, drawn)| match drawn.get() {
            Some(drawn) => {
                let wait = drawn.saturating_duration_since(*taken).as_micros();
                waits.push(u32::try_from(wait).unwrap_or(u32::MAX));
                false
            }
            None => now.saturating_duration_since(*taken) < PATIENCE,
        });
        waits.sort_unstable();
        if self.windows.len() == WINDOWS {
            self.windows.pop_front();
        }
        self.windows.push_back(waits);

        let pictures: usize = self.windows.iter().map(Vec::len).sum();
        let long = self
            .windows
            .iter()
            .flatten()
            .filter(|wait| u128::from(**wait) > LONG.as_micros())
            .count();
        let limit = if self.card_full {
            CLEAR_PERCENT
        } else {
            FULL_PERCENT
        };
        let full =
            self.windows.len() == WINDOWS && pictures >= FEWEST && long * 100 >= pictures * limit;
        let changed = (full != self.card_full).then_some(full);
        self.card_full = full;

        let waits = &self.windows[self.windows.len() - 1];
        let at = |percent: usize| waits[(waits.len() * percent).div_ceil(100).max(1) - 1];
        let drawing = (!waits.is_empty()).then(|| Drawing {
            pictures: waits.len(),
            p50_us: at(50),
            p95_us: at(95),
            max_us: at(100),
            mean_us: mean(waits),
            card_full: full,
        });
        (drawing, changed)
    }
}

fn mean(waits: &[u32]) -> u32 {
    let sum: u64 = waits.iter().map(|wait| u64::from(*wait)).sum();
    u32::try_from(sum / waits.len().max(1) as u64).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERY: Duration = Duration::from_millis(250);

    /// Twenty pictures, each drawn so many microseconds after the stream took it.
    fn window(waits: &mut DrawingWait, us: impl Fn(u64) -> u64) -> (Option<Drawing>, Option<bool>) {
        let start = Instant::now();
        for picture in 0..20 {
            let at = start + EVERY * picture;
            let drawn = Drawn::default();
            waits.take(at, &drawn);
            drawn
                .set(at + Duration::from_micros(us(picture.into())))
                .unwrap();
        }
        waits.window(start + EVERY * 20)
    }

    #[test]
    fn a_picture_waits_from_when_it_was_taken_until_it_is_drawn() {
        let mut waits = DrawingWait::default();
        let (at, ms) = (Instant::now(), Duration::from_millis);
        let [before, after, pending, never] = [(); 4].map(|()| Drawn::default());
        // The card was done before the stream looked: no wait.
        before.set(at).unwrap();
        waits.take(at + ms(3), &before);
        after.set(at + ms(9)).unwrap();
        waits.take(at + ms(4), &after);
        waits.take(at + ms(4_900), &pending);
        waits.take(at + ms(100), &never);
        let (drawing, _) = waits.window(at + ms(5_000));
        assert_eq!(
            drawing,
            Some(Drawing {
                pictures: 2,
                p50_us: 0,
                p95_us: 5_000,
                max_us: 5_000,
                mean_us: 2_500,
                card_full: false,
            })
        );
        // The one still being drawn counts in the next window; the one that never was, nowhere.
        pending.set(at + ms(5_007)).unwrap();
        let _ = never.set(at + ms(5_100));
        let (drawing, _) = waits.window(at + ms(10_000));
        assert_eq!(
            drawing.map(|all| (all.pictures, all.max_us)),
            Some((1, 107_000))
        );
        assert_eq!(waits.window(at + ms(15_000)), (None, None));
    }

    #[test]
    fn the_wait_is_not_booked_as_encoding() {
        let mut waits = DrawingWait::default();
        let drawing = window(&mut waits, |_| 12_000).0.unwrap();
        assert_eq!(drawing.encoding_ms(17., 300), Some(5.));
        assert_eq!(drawing.encoding_ms(11., 300), Some(0.), "of other pictures");
        assert_eq!(drawing.encoding_ms(0., 0), None, "drawn and never encoded");
    }

    #[test]
    fn an_idle_card_is_never_called_full() {
        // The slowest idle recording: a Radeon 780M at 4K HDR, 3.4 to 5.4 ms.
        let mut waits = DrawingWait::default();
        for _ in 0..40 {
            let (drawing, changed) = window(&mut waits, |picture| 3_400 + picture * 100);
            assert_eq!((drawing.unwrap().card_full, changed), (false, None));
        }
    }

    #[test]
    fn a_full_card_is_named_once_and_until_it_has_time_again() {
        let mut waits = DrawingWait::default();
        // A Radeon 780M beside a full card: most pictures wait 0.4 ms, one in five 12 ms.
        let full = |picture: u64| {
            if picture.is_multiple_of(5) {
                12_000
            } else {
                400
            }
        };
        for _ in 1..WINDOWS {
            assert_eq!(window(&mut waits, full).1, None, "too early to tell");
        }
        assert_eq!(window(&mut waits, full).1, Some(true));
        let (drawing, changed) = window(&mut waits, full);
        assert_eq!((drawing.unwrap().card_full, changed), (true, None));
        // It stays named until almost no picture of the last 30 seconds waited.
        let mut ended = 0;
        while window(&mut waits, |_| 400).1 != Some(false) {
            ended += 1;
        }
        assert_eq!(ended, 4);
        assert_eq!(window(&mut waits, |_| 400).1, None);
    }

    #[test]
    fn a_level_that_loads_or_a_still_screen_is_no_full_card() {
        let mut waits = DrawingWait::default();
        for at in 0..30 {
            // Two seconds of a full card in thirty.
            let load = |picture: u64| {
                if at % 6 == 0 && picture < 8 {
                    30_000
                } else {
                    900
                }
            };
            assert_eq!(window(&mut waits, load).1, None);
        }
        let mut still = DrawingWait::default();
        for _ in 0..30 {
            let (at, drawn) = (Instant::now(), Drawn::default());
            still.take(at, &drawn);
            drawn.set(at + LONG * 2).unwrap();
            assert_eq!(still.window(at + EVERY * 20).1, None);
        }
    }
}
