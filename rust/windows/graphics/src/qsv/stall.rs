//! Notices an H.264 stream that stands still although its pictures change.
//!
//! When a keyframe needs more than the encoder's bitrate buffer allows, Intel's encoder skips every
//! picture after it: a few bytes that say "as before". Often that ends by itself, but with a detailed
//! picture at a low bitrate it can last for good, nothing reports it, and another keyframe only starts
//! it over. A larger buffer ends it (Intel's Linux driver, Gen 9.5, December 2026).

use butterpollo_media_policy::rtsp::Negotiated;

/// Up to 17 skipped pictures ended by themselves.
const PICTURES: u32 = 30;

#[derive(Default)]
pub(super) struct Stall {
    /// New pictures skipped since the last keyframe; none once one of them was not.
    skipped: Option<u32>,
}

impl Stall {
    /// `real` is the encoded picture's length without padding. A `repeat` of the picture before is
    /// rightly skipped.
    pub(super) fn picture(&mut self, real: usize, idr: bool, repeat: bool, coded: &Negotiated) {
        if idr {
            self.skipped = Some(0);
        } else if real > longest_skipped(coded) {
            self.skipped = None;
        } else if !repeat {
            self.skipped = self.skipped.map(|skipped| skipped + 1);
        }
    }

    /// Whether that has gone on for half a second.
    pub(super) fn lasts(&self, coded: &Negotiated) -> bool {
        let half = coded.fps_millihz() / 2000;
        coded.codec == 0 && self.skipped >= Some(half.max(PICTURES))
    }
}

/// A picture in which nothing changed has 34 bytes at 864x480, 48 at 720p, 80 at 1080p and 249 at 4K.
fn longest_skipped(coded: &Negotiated) -> usize {
    let blocks = coded.width.div_ceil(16) * coded.height.div_ceil(16);
    (24 * coded.slices.clamp(1, 16) + blocks / 100) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(width: u32, height: u32, fps: u32) -> Negotiated {
        Negotiated {
            width,
            height,
            fps,
            ..Default::default()
        }
    }

    /// The picture after which the stream counts as standing still.
    fn noticed(coded: &Negotiated, picture: impl Fn(u32) -> (usize, bool, bool)) -> Option<u32> {
        let mut stall = Stall::default();
        (0..240).find(|&n| {
            let (real, idr, repeat) = picture(n);
            stall.picture(real, idr, repeat, coded);
            stall.lasts(coded)
        })
    }

    #[test]
    fn what_a_chip_wrote_standing_still_is_noticed_after_half_a_second() {
        for (width, height, fps, skipped, after) in [
            (864, 480, 60, 34, 30),
            (1280, 720, 60, 48, 30),
            (1920, 1080, 60, 80, 30),
            (1920, 1080, 120, 80, 60),
            (1920, 1080, 30, 80, 30),
            (3840, 2160, 60, 249, 30),
        ] {
            let coded = stream(width, height, fps);
            let stands = |n| (if n == 0 { 49_700 } else { skipped }, n == 0, false);
            assert_eq!(noticed(&coded, stands), Some(after), "{width} {fps}");
            let hevc = Negotiated {
                codec: 1,
                ..coded.clone()
            };
            assert_eq!(noticed(&hevc, stands), None, "{width} {fps}");
        }
    }

    #[test]
    fn a_stream_that_moves_or_shows_the_same_picture_does_not_stand_still() {
        let coded = stream(1920, 1080, 60);
        // The longest that ended by itself, after each of two keyframes.
        let ends = |n: u32| {
            (
                if n % 120 < 18 { 80 } else { 4_000 },
                n.is_multiple_of(120),
                false,
            )
        };
        assert_eq!(noticed(&coded, ends), None);
        // A still page: the picture before again, or new ones once it was sharp.
        let repeats = |n| (if n == 0 { 30_000 } else { 80 }, n == 0, n > 0);
        assert_eq!(noticed(&coded, repeats), None);
        let sharp = |n| (if n < 10 { 5_000 } else { 80 }, n == 0, false);
        assert_eq!(noticed(&coded, sharp), None);
        // Repeats in between do not hide it. They only don't count.
        let between = |n: u32| (if n == 0 { 30_000 } else { 80 }, n == 0, n % 2 == 1);
        assert_eq!(noticed(&coded, between), Some(60));
    }
}
