//! What an NVIDIA image enhancement (RTX HDR, RTX Video) costs a stream's pictures.
//!
//! The card enhances a picture before it encodes it, and nothing waits for that on the host. So the
//! time is part of the encoding time in every statistic (`encode_*`, `stage_encode_hw_ms`, the
//! figures clients show), where it reads as a slow encoder. This module keeps it apart, for the few
//! pictures a second the card timed, and says when RTX Video takes too much of a picture's time.
//! No other figure changes, and nothing is ever turned off for it.

use crate::nvidia_enhance::Enhancement;
use serde::Serialize;
use std::time::Duration;

/// RTX Video takes too much while half of the pictures need more than this share of a picture's
/// time, in percent: the game and the encoder need the card too.
const SLOW_PERCENT: u128 = 50;
/// It is fine again below this share.
const FINE_PERCENT: u128 = 40;
/// So many windows of 5 s in a row have to say so, either way.
const WINDOWS: u8 = 2;
/// Fewer timed pictures than this in a window (a still screen) say nothing.
const FEWEST: usize = 8;

/// The times of one window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Cost {
    /// `rtx_hdr` or `rtx_video`.
    pub enhancement: &'static str,
    pub pictures: usize,
    pub p50_us: u32,
    pub p95_us: u32,
    pub max_us: u32,
    /// RTX Video keeps taking too much of a picture's time.
    pub slow: bool,
}

/// One stream's times.
#[derive(Debug, Default)]
pub struct EnhancementCost {
    running: Enhancement,
    times: Vec<u32>,
    /// Windows in a row that speak against `slow` as it stands.
    against: u8,
    slow: bool,
}

impl EnhancementCost {
    /// The enhancement that runs now, and how long the card took for a picture when it timed one.
    pub fn picture(&mut self, running: Enhancement, took: Option<Duration>) {
        if running != self.running {
            self.running = running;
            self.times.clear();
        }
        if let Some(took) = took {
            self.times
                .push(u32::try_from(took.as_micros()).unwrap_or(u32::MAX));
        }
    }

    /// Ends a window of a stream with a picture every `period`: its figures (`None` without a timed
    /// picture), and whether RTX Video became too slow (`Some(true)`) or is fine again
    /// (`Some(false)`).
    pub fn window(&mut self, period: Duration) -> (Option<Cost>, Option<bool>) {
        let mut times = std::mem::take(&mut self.times);
        times.sort_unstable();
        let at = |percent: usize| times[(times.len() * percent).div_ceil(100).max(1) - 1];

        let was = self.slow;
        if self.running != Enhancement::RtxVideo {
            (self.slow, self.against) = (false, 0);
        } else if times.len() >= FEWEST {
            let share = u128::from(at(50)) * 100;
            let turned = if self.slow {
                share < period.as_micros() * FINE_PERCENT
            } else {
                share > period.as_micros() * SLOW_PERCENT
            };
            self.against = if turned { self.against + 1 } else { 0 };
            if self.against == WINDOWS {
                (self.slow, self.against) = (!self.slow, 0);
            }
        }

        let enhancement = match self.running {
            Enhancement::None => None,
            Enhancement::RtxHdr => Some("rtx_hdr"),
            Enhancement::RtxVideo => Some("rtx_video"),
        };
        let cost = enhancement.filter(|_| !times.is_empty()).map(|name| Cost {
            enhancement: name,
            pictures: times.len(),
            p50_us: at(50),
            p95_us: at(95),
            max_us: at(100),
            slow: self.slow,
        });
        (cost, (self.slow != was).then_some(self.slow))
    }
}

/// The stream's warning while RTX Video takes too much.
pub fn slow_message(cost: &Cost, period: Duration) -> String {
    let ms = format!("{:.0}", f64::from(cost.p50_us) / 1000.);
    let period = format!("{:.1}", period.as_secs_f64() * 1000.);
    format!(
        "RTX Video enhancement delays every picture by about {ms} ms, and at this frame rate there are only {period} ms for each. For less delay, lower its Processing scale or turn it off."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ60: Duration = Duration::from_micros(16_667);
    const HZ120: Duration = Duration::from_micros(8_333);

    /// Twenty pictures of RTX Video, each so many microseconds long.
    fn window(
        cost: &mut EnhancementCost,
        period: Duration,
        us: impl Fn(u64) -> u64,
    ) -> (Option<Cost>, Option<bool>) {
        for picture in 0..20 {
            cost.picture(
                Enhancement::RtxVideo,
                Some(Duration::from_micros(us(picture))),
            );
        }
        cost.window(period)
    }

    #[test]
    fn it_warns_once_above_half_of_a_picture_and_clears_below_two_fifths() {
        // The period, a time just within half of it, one just above, and one either side of 40 %.
        for (period, within, above, still, fine) in [
            (HZ60, 8_300, 8_400, 6_700, 6_600),
            (HZ120, 4_100, 4_200, 3_400, 3_300),
        ] {
            let mut cost = EnhancementCost::default();
            for _ in 0..10 {
                assert_eq!(window(&mut cost, period, |_| within).1, None);
            }
            assert_eq!(window(&mut cost, period, |_| above).1, None, "too early");
            let (figures, turned) = window(&mut cost, period, |_| above);
            assert_eq!((figures.unwrap().slow, turned), (true, Some(true)));
            for time in [above, within, still, above] {
                let (figures, turned) = window(&mut cost, period, |_| time);
                assert_eq!((figures.unwrap().slow, turned), (true, None), "not again");
            }
            assert_eq!(window(&mut cost, period, |_| fine).1, None);
            let (figures, turned) = window(&mut cost, period, |_| fine);
            assert_eq!((figures.unwrap().slow, turned), (false, Some(false)));
            assert_eq!(window(&mut cost, period, |_| fine).1, None);
        }
    }

    #[test]
    fn the_same_time_is_fine_at_60_fps_and_too_much_at_120() {
        let mut cost = EnhancementCost::default();
        for _ in 0..4 {
            assert_eq!(window(&mut cost, HZ60, |_| 6_000).1, None);
        }
        assert_eq!(window(&mut cost, HZ120, |_| 6_000).1, None);
        assert_eq!(window(&mut cost, HZ120, |_| 6_000).1, Some(true));
    }

    #[test]
    fn spikes_and_one_slow_window_are_no_warning() {
        let mut cost = EnhancementCost::default();
        for at in 0..20 {
            // Nine of twenty pictures far too slow, and every other window slow as a whole.
            let spikes = |picture: u64| if picture < 9 { 60_000 } else { 3_000 };
            assert_eq!(window(&mut cost, HZ60, spikes).1, None);
            let slow = if at % 2 == 0 { 30_000 } else { 3_000 };
            assert_eq!(window(&mut cost, HZ60, |_| slow).1, None);
        }
    }

    #[test]
    fn a_still_screen_changes_nothing_and_turning_it_off_clears_the_warning() {
        let mut cost = EnhancementCost::default();
        window(&mut cost, HZ60, |_| 20_000);
        assert_eq!(window(&mut cost, HZ60, |_| 20_000).1, Some(true));
        for _ in 0..5 {
            assert_eq!(cost.window(HZ60), (None, None));
            cost.picture(Enhancement::RtxVideo, Some(Duration::from_millis(1)));
            let (figures, turned) = cost.window(HZ60);
            assert_eq!((figures.unwrap().slow, turned), (true, None));
        }
        cost.picture(Enhancement::RtxVideo, Some(Duration::from_millis(20)));
        cost.picture(Enhancement::None, None);
        assert_eq!(cost.window(HZ60), (None, Some(false)));
        assert_eq!(cost.window(HZ60), (None, None));
    }

    #[test]
    fn rtx_hdr_is_timed_but_never_warned_about() {
        let mut cost = EnhancementCost::default();
        for _ in 0..4 {
            for ms in 1..=20 {
                cost.picture(Enhancement::RtxHdr, Some(Duration::from_millis(ms * 2)));
            }
            assert_eq!(
                cost.window(HZ120),
                (
                    Some(Cost {
                        enhancement: "rtx_hdr",
                        pictures: 20,
                        p50_us: 20_000,
                        p95_us: 38_000,
                        max_us: 40_000,
                        slow: false,
                    }),
                    None
                )
            );
        }
    }

    #[test]
    fn the_warning_names_the_time_and_both_remedies() {
        let mut cost = EnhancementCost::default();
        let (figures, _) = window(&mut cost, HZ120, |_| 13_400);
        let message = slow_message(&figures.unwrap(), HZ120);
        assert_eq!(
            message,
            "RTX Video enhancement delays every picture by about 13 ms, and at this frame rate there are only 8.3 ms for each. For less delay, lower its Processing scale or turn it off."
        );
    }
}
