//! The highest bitrate the levels of H.264, HEVC and AV1 allow.
//!
//! A hardware encoder writes a level into its stream, and no level holds more
//! than its table says. A rate over the highest level's is an invalid request:
//! the driver refuses it at best.

use crate::rtsp::MAX_BITRATE_KBPS;

/// A codec level: 6.2 is `Level(6, 2)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Level(pub u8, pub u8);

/// H.264 table A-1, `MaxBR` in units of 1000 bit/s.
const H264: [(Level, u32); 7] = [
    (Level(4, 0), 20_000),
    (Level(4, 1), 50_000),
    (Level(5, 0), 135_000),
    (Level(5, 1), 240_000),
    (Level(6, 0), 240_000),
    (Level(6, 1), 480_000),
    (Level(6, 2), 800_000),
];
/// H.265 table A.8, `MaxBR` of the High tier in units of 1000 bit/s.
const HEVC: [(Level, u32); 8] = [
    (Level(4, 0), 30_000),
    (Level(4, 1), 50_000),
    (Level(5, 0), 100_000),
    (Level(5, 1), 160_000),
    (Level(5, 2), 240_000),
    (Level(6, 0), 240_000),
    (Level(6, 1), 480_000),
    (Level(6, 2), 800_000),
];
/// AV1 annex A.3, `HighMbps`. Levels 7.x, which GeForce RTX 40 and 50 drivers
/// report, are not in the published table: these are libaom's
/// (`av1/encoder/level.c`).
const AV1: [(Level, u32); 9] = [
    (Level(4, 0), 30_000),
    (Level(4, 1), 50_000),
    (Level(5, 0), 100_000),
    (Level(5, 1), 160_000),
    (Level(5, 2), 240_000),
    (Level(6, 1), 480_000),
    (Level(6, 2), 800_000),
    (Level(7, 1), 960_000),
    (Level(7, 2), 1_600_000),
];
/// The highest AV1 level of the published standard.
const AV1_TOP: Level = Level(6, 3);

/// The highest bitrate, in Kbps, that `codec` (0 H.264, 1 HEVC, 2 AV1) allows
/// at `level` in its highest tier and the profile the stream uses, never above
/// what a stream may ask for ([`MAX_BITRATE_KBPS`]). Without a level it is the
/// standard's highest.
pub fn max_bitrate_kbps(codec: u8, level: Option<Level>, yuv444: bool, ten_bit: bool) -> u32 {
    let (table, top): (&[(Level, u32)], Level) = match codec {
        0 => (&H264, Level(6, 2)),
        1 => (&HEVC, Level(6, 2)),
        2 => (&AV1, AV1_TOP),
        _ => return MAX_BITRATE_KBPS,
    };
    let level = level.unwrap_or(top);
    let base = table
        .iter()
        .rev()
        .find(|(entry, _)| *entry <= level)
        .map_or(table[0].1, |(_, kbps)| *kbps);
    // What the profile multiplies it by, in percent: H.264 table A-2 (High,
    // High 10, High 4:4:4 Predictive), H.265 table A.10 (Main and Main 10,
    // Main 4:4:4, Main 4:4:4 10), AV1 `BitrateProfileFactor` (Main, High).
    let percent = match (codec, yuv444, ten_bit) {
        (0, true, _) => 400,
        (0, false, true) => 300,
        (0, false, false) => 125,
        (1, true, true) => 250,
        (1 | 2, true, _) => 200,
        _ => 100,
    };
    (base / 100 * percent).min(MAX_BITRATE_KBPS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_highest_level_bounds_each_codec_and_profile() {
        let top = |codec, yuv444, ten| max_bitrate_kbps(codec, None, yuv444, ten);
        // HEVC Main and Main 10 end at 800 Mbps, whichever the bit depth.
        assert_eq!(
            (top(1, false, false), top(1, false, true)),
            (800_000, 800_000)
        );
        assert_eq!(
            (top(1, true, false), top(1, true, true)),
            (1_600_000, 2_000_000)
        );
        // H.264 High is allowed a quarter more than Main.
        assert_eq!(top(0, false, false), 1_000_000);
        assert_eq!(
            (top(0, false, true), top(0, true, false)),
            (2_000_000, 2_000_000)
        );
        assert_eq!(
            (top(2, false, true), top(2, true, false)),
            (800_000, 1_600_000)
        );
    }

    #[test]
    fn a_lower_level_allows_less_and_one_between_entries_rounds_down() {
        let hevc = |major, minor| max_bitrate_kbps(1, Some(Level(major, minor)), false, true);
        assert_eq!(hevc(6, 2), 800_000);
        assert_eq!(hevc(6, 1), 480_000);
        assert_eq!(hevc(6, 0), 240_000);
        assert_eq!(hevc(5, 1), 160_000);
        // A level newer than the table keeps its last entry.
        assert_eq!(hevc(7, 0), 800_000);
        assert_eq!(
            max_bitrate_kbps(0, Some(Level(5, 2)), false, false),
            300_000
        );
        assert_eq!(max_bitrate_kbps(0, Some(Level(4, 2)), false, false), 62_500);
        let av1 = |major, minor| max_bitrate_kbps(2, Some(Level(major, minor)), false, true);
        assert_eq!((av1(5, 3), av1(6, 0)), (240_000, 240_000));
        assert_eq!((av1(7, 0), av1(7, 3)), (800_000, 1_600_000));
    }
}
