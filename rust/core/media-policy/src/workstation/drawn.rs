//! What a window's stream makes of the rate at which Windows draws its session: 30 pictures a
//! second by itself, or 60 when the host asked for it as it opened the session.

use std::time::{Duration, Instant};

/// Enough for a window where Windows draws no more, on battery, and beside a streamed game.
pub const CALM_FPS: u32 = 30;

/// The rate for a window's encoder, which gives every picture the bits of its share of a second.
/// An encoder set to 60 for a session drawn 30 times would give each picture half its bits.
/// `drawn` is Windows' own rate for the session, if it told. `in_place` is false for an encoder
/// that starts over with a keyframe to take a new bitrate, which [`PictureBits`] needs.
#[must_use]
pub fn window_fps(asked: u32, drawn: Option<f64>, in_place: bool) -> u32 {
    // Between the two rates Windows knows, 32 and 58 or more.
    let faster = in_place && drawn.is_some_and(|drawn| drawn >= 45.);
    if faster { asked } else { asked.min(CALM_FPS) }
}

/// Keeps a picture as sharp as at [`CALM_FPS`] where a window changes no faster than that.
///
/// Each period of the encoder's rate earns one share of the bitrate. A picture that comes as late
/// as one at [`CALM_FPS`] takes as many shares as that has, so one change of a still page isn't
/// sent with half its bits. Over time no more shares are taken than earned.
#[derive(Clone, Debug)]
pub struct PictureBits {
    period: Duration,
    /// A picture's shares at [`CALM_FPS`].
    most: f64,
    saved: f64,
    sent: Option<Instant>,
}

impl PictureBits {
    /// How much earlier, in periods, a picture may come and still count as late: Windows draws at
    /// its own beat, and a video at 30 has gaps of 30 and 45 ms where somebody made it 66.
    const EARLY: f64 = 0.25;
    /// Shares kept beyond one picture's, for gaps that vary.
    const SPARE: f64 = 2.;

    #[must_use]
    pub fn new(fps_millihz: u32) -> Self {
        let fps = f64::from(fps_millihz.max(1)) / 1000.;
        let most = (fps / f64::from(CALM_FPS)).clamp(1., 2.);
        Self {
            period: Duration::from_secs_f64(1. / fps),
            most,
            saved: most + Self::SPARE,
            sent: None,
        }
    }

    /// The encoder's bitrate for a picture at `now` where the stream's own is `kbps`: that, or all
    /// that a picture may take. Nothing in between, as each change costs the encoder something.
    /// `limit` is the most it takes, none if it can't change its bitrate.
    pub fn picture(&mut self, now: Instant, kbps: u32, limit: Option<u32>) -> u32 {
        let earned = self.sent.map_or(self.most, |sent| {
            now.saturating_duration_since(sent).as_secs_f64() / self.period.as_secs_f64()
        });
        self.saved = (self.saved + earned).min(self.most + Self::SPARE);
        let full = (f64::from(kbps) * self.most) as u32;
        let whole = earned + Self::EARLY >= self.most
            && self.saved >= self.most
            && limit.is_some_and(|limit| full <= limit);
        self.saved = (self.saved - if whole { self.most } else { 1. }).max(0.);
        self.sent = Some(now);
        if whole { full } else { kbps }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The bitrates of pictures `gap` apart, after a pause.
    fn bitrates(fps: u32, gap: Duration, count: u32, limit: Option<u32>) -> Vec<u32> {
        let start = Instant::now();
        let mut bits = PictureBits::new(fps * 1000);
        (0..count)
            .map(|n| bits.picture(start + gap * n, 8_000, limit))
            .collect()
    }
    const ANY: Option<u32> = Some(u32::MAX);

    #[test]
    fn a_session_drawn_30_times_a_second_keeps_its_encoder_at_30() {
        assert_eq!(window_fps(60, Some(66.), true), 60);
        assert_eq!(window_fps(60, Some(32.), true), 30);
        assert_eq!(window_fps(60, None, true), 30);
        // Quick Sync would answer each change of the bitrate with a keyframe.
        assert_eq!(window_fps(60, Some(66.), false), 30);
        // Nobody asked for more.
        assert_eq!(window_fps(30, Some(66.), true), 30);
        assert_eq!(window_fps(24, Some(32.), true), 24);
    }

    #[test]
    fn a_window_that_changes_30_times_a_second_or_once_keeps_its_sharpness() {
        for gap in [33_333, 40_000, 1_000_000] {
            let sent = bitrates(60, Duration::from_micros(gap), 60, ANY);
            assert!(sent.iter().all(|kbps| *kbps == 16_000), "{gap}: {sent:?}");
        }
        // A video at 30 where Windows draws 58: two beats, now and then one. Where somebody set
        // Microsoft's own number for the whole PC it draws 66: two beats, now and then three.
        for (beat, every, odd) in [(17_241, 29, 1), (15_152, 5, 3)] {
            let mut bits = PictureBits::new(60_000);
            let (mut at, mut beats) = (Instant::now(), 2);
            for picture in 1..300 {
                let kbps = bits.picture(at, 8_000, ANY);
                let expected = if beats == 1 { 8_000 } else { 16_000 };
                assert_eq!(kbps, expected, "{beat}: {picture}");
                beats = if picture % every == 0 { odd } else { 2 };
                at += Duration::from_micros(beat) * beats;
            }
        }
        // Half of that second is as many bits as an encoder at 30 takes.
        assert!(
            bitrates(30, Duration::from_millis(33), 60, ANY)
                .iter()
                .all(|kbps| *kbps == 8_000)
        );
    }

    #[test]
    fn a_window_that_changes_faster_gets_an_even_share_of_each_second() {
        for gap in [15_152, 16_667, 20_000, 25_000, 28_000] {
            let sent = bitrates(60, Duration::from_micros(gap), 100, ANY);
            // Only the first one after the pause has more.
            assert_eq!(sent[0], 16_000);
            assert!(sent[1..].iter().all(|kbps| *kbps == 8_000), "{gap}");
        }
    }

    #[test]
    fn no_stretch_gets_more_bits_than_the_limit() {
        for gap_us in (16_700..60_000).step_by(700) {
            let gap = Duration::from_micros(gap_us);
            let sent = bitrates(60, gap, 400, ANY);
            let shares: f64 = sent.iter().map(|kbps| f64::from(*kbps) / 8_000.).sum();
            let periods = (gap * 399).as_secs_f64() * 60.;
            assert!(shares <= periods + 4., "{gap_us}: {shares} of {periods}");
        }
    }

    #[test]
    fn an_encoder_that_takes_no_more_keeps_the_streams_bitrate() {
        for limit in [None, Some(12_000)] {
            let sent = bitrates(60, Duration::from_millis(100), 5, limit);
            assert_eq!(sent, [8_000; 5]);
        }
    }
}
