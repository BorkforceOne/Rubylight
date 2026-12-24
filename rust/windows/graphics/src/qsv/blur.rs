//! Notices an H.264 stream that is blurred although it leaves much of its bitrate unused.
//!
//! With a detailed picture the usual bitrate buffer can be too small for Intel's encoder: it encodes
//! as coarsely as it can and fills the rest of the bitrate with padding. Dense foliage at 12 Mbps in
//! 1080p used 17 % of it. A menu or a page of text leaves bitrate unused as well, because it needs no
//! more, and at a low bitrate it is coarse, too. What it uses then is less by far.

use butterpollo_media_policy::rtsp::Negotiated;
use std::time::{Duration, Instant};

const SECONDS: usize = 4;
/// Of streams that used less than `UNUSED_PERCENT` of their bitrate for `SECONDS`, blurred motion had
/// an average quantizer of 37.9 and more and used 16 % and more in every second. Menus and pages came
/// to 39.1, but then used 8 % at most (Intel's Linux driver, Gen 9.5, December 2026).
const COARSE: u64 = 37;
const LITTLE_PERCENT: u64 = 10;
const UNUSED_PERCENT: u64 = 60;

#[derive(Clone, Copy, Default)]
struct Second {
    bytes: u64,
    /// Each picture's quantizer times its bytes: a skipped picture's says nothing.
    coarseness: u64,
}

#[derive(Default)]
pub(super) struct Blur {
    current: Second,
    pictures: u32,
    seconds: [Second; SECONDS],
    full: usize,
}

impl Blur {
    /// `real` is the encoded picture's length without padding, `quantizer` 0 (all but exact, or not
    /// told) to 51. A `repeat` of the picture before doesn't count: it needs next to nothing.
    pub(super) fn picture(
        &mut self,
        real: usize,
        quantizer: u16,
        repeat: bool,
        coded: &Negotiated,
    ) {
        if repeat {
            return;
        }
        self.current.bytes += real as u64;
        self.current.coarseness += real as u64 * u64::from(quantizer);
        self.pictures += 1;
        if self.pictures >= coded.fps_millihz().div_ceil(1000).max(1) {
            self.seconds.rotate_left(1);
            self.seconds[SECONDS - 1] = std::mem::take(&mut self.current);
            self.pictures = 0;
            self.full = (self.full + 1).min(SECONDS);
        }
    }

    /// Whether the last seconds were blurred, at a bitrate of `applied_kbps`. Each of them: a coarse
    /// keyframe with next to nothing behind it is a page nobody touches.
    pub(super) fn lasts(&self, applied_kbps: u32) -> bool {
        if self.full < SECONDS {
            return false;
        }
        let bytes: u64 = self.seconds.iter().map(|second| second.bytes).sum();
        let second = u64::from(applied_kbps) * 125;
        let blurred = |one: &Second| {
            one.bytes * 100 >= second * LITTLE_PERCENT
                && one.coarseness >= one.bytes.max(1) * COARSE
        };
        bytes * 100 < second * SECONDS as u64 * UNUSED_PERCENT && self.seconds.iter().all(blurred)
    }
}

/// When the connection last had trouble. A larger buffer makes larger keyframes, which would hurt then.
#[derive(Default)]
pub(super) struct Line(Option<Instant>);

impl Line {
    const CALM: Duration = Duration::from_secs(10);

    pub(super) fn trouble(&mut self, now: Instant) {
        self.0 = Some(now);
    }

    pub(super) fn calm(&self, now: Instant) -> bool {
        self.0
            .is_none_or(|at| now.saturating_duration_since(at) >= Self::CALM)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The picture after which the stream counts as blurred, at 12 Mbps.
    fn noticed(coded: &Negotiated, picture: impl Fn(u32) -> (usize, u16, bool)) -> Option<u32> {
        let mut blur = Blur::default();
        (0..1200).find(|&n| {
            let (bytes, quantizer, repeat) = picture(n);
            blur.picture(bytes, quantizer, repeat, coded);
            blur.lasts(12_000)
        })
    }

    #[test]
    fn coarse_pictures_at_an_unused_bitrate_are_noticed_after_four_seconds() {
        let coded = Negotiated {
            width: 1920,
            height: 1080,
            fps: 60,
            ..Default::default()
        };
        // A picture's share is 25,000 bytes.
        for (case, bytes, quantizer, after) in [
            ("dense foliage", 4_500, 49, Some(239)),
            ("mild foliage", 13_000, 38, Some(239)),
            ("coarse, but it has no more bitrate", 25_000, 45, None),
            ("scrolling text", 12_000, 29, None),
            ("a driver that tells no quantizer", 4_500, 0, None),
            ("a menu that moves a little", 600, 34, None),
            ("a coarse page with a caret", 1_900, 39, None),
            ("a desktop where nothing changes", 80, 26, None),
        ] {
            let found = noticed(&coded, |_| (bytes, quantizer, false));
            assert_eq!(found, after, "{case}");
        }
        // A page nobody touches: a coarse keyframe, and next to nothing behind it.
        let page = |n: u32| match n {
            0 => (120_000, 45, false),
            _ => (80, 26, false),
        };
        assert_eq!(noticed(&coded, page), None);
        // The picture before again, which counts neither way.
        assert_eq!(noticed(&coded, |n| (4_500, 49, n > 0)), None);
        assert_eq!(noticed(&coded, |n| (4_500, 49, n % 2 == 1)), Some(478));
    }

    #[test]
    fn a_line_is_calm_ten_seconds_after_its_last_trouble() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut line = Line::default();
        assert!(line.calm(start));
        line.trouble(at(0));
        line.trouble(at(5));
        assert!(!line.calm(at(14)) && line.calm(at(15)));
    }
}
