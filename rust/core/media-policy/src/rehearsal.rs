//! When the host may rehearse a stream's encoder after its startup probe. The rehearsal runs the
//! graphics driver's conversion and encoder once, so a driver that fails there could take the
//! host, the GPU or Windows down at every start. A note on disk breaks that circle: it counts a
//! rehearsal before it begins, and is taken back when that ended well or the host stopped in good
//! order. [`TRIES`] in a row that did not end turn the rehearsal off for the same driver and host
//! version; one alone can be a power cut. A driver seen to fail turns it off at once. The first
//! stream then waits for the driver as it did without a rehearsal, and nothing else is lost.

/// First line of the note, to tell a whole one from what a crash left of it.
const TITLE: &str = "encoder rehearsal did not end well with:";

/// Rehearsals in a row that may be left without an end before there is no other.
pub const TRIES: u32 = 2;
/// A rehearsal that still runs after this long hangs in the driver. All of it took 5.7 s at the
/// most, and [`Ended::NoPicture`] comes after five more.
const HANGS: std::time::Duration = std::time::Duration::from_secs(60);

/// The note to keep on disk with `key` (host version, GPU and driver) after `unfinished`
/// rehearsals that did not end, the one about to begin among them.
pub fn note(key: &str, unfinished: u32) -> String {
    format!("{TITLE}\n{key}\nunfinished: {unfinished}")
}

/// How many rehearsals with `key` did not end, by the note `found`. One for another driver or
/// host version is out of date; one that cannot be read counts as [`TRIES`].
pub fn unfinished(found: Option<&str>, key: &str) -> u32 {
    let Some(found) = found else {
        return 0;
    };
    let noted = found
        .strip_prefix(TITLE)
        .and_then(|rest| rest.strip_prefix('\n'))
        .and_then(|rest| rest.rsplit_once("\nunfinished: "))
        .and_then(|(noted, count)| Some((noted, count.parse().ok()?)));
    match noted {
        Some((noted, _)) if noted != key => 0,
        Some((_, count)) => count,
        None => TRIES,
    }
}

/// What the note says after the host stopped in good order while a rehearsal ran for `ran`, with
/// `before` unfinished ones until then. The driver was only busy, unless it hangs.
pub fn after_stop(before: u32, ran: std::time::Duration) -> u32 {
    before + u32::from(ran >= HANGS)
}

/// How the rehearsal of one stream ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// It encoded its picture.
    Encoded,
    /// It made way for a stream, or the host stops.
    Stopped,
    /// The driver refused it and still works.
    Refused,
    /// The encoder never gave its picture back: it hangs.
    NoPicture,
    /// Windows reset the GPU.
    DeviceLost,
}

impl Ended {
    /// Whether the next bit depth may follow. A driver that just failed is left alone.
    pub fn goes_on(self) -> bool {
        self == Self::Encoded
    }
    /// What the note says afterwards, with `before` unfinished rehearsals until this one.
    pub fn unfinished(self, before: u32) -> u32 {
        match self {
            Self::NoPicture | Self::DeviceLost => TRIES,
            // It proved nothing.
            Self::Stopped => before,
            Self::Encoded | Self::Refused => 0,
        }
    }
}

/// The streams to rehearse for the codecs the probe found (`SCM_*` bits), as (codec, HDR): the
/// most capable codec most streams use, once for each bit depth, because each has shaders and a
/// session setup of its own.
pub fn streams(flags: u32) -> Vec<(u8, bool)> {
    const H264: u32 = 0x1;
    const HEVC: u32 = 0x100;
    const HEVC_HDR: u32 = 0x200;
    const AV1: u32 = 0x1_0000;
    const AV1_HDR: u32 = 0x2_0000;
    let first = |choices: [(u32, u8, bool); 3]| {
        choices
            .into_iter()
            .find(|(bit, ..)| flags & bit != 0)
            .map(|(_, codec, hdr)| (codec, hdr))
    };
    let sdr = first([(HEVC, 1, false), (AV1, 2, false), (H264, 0, false)]);
    let hdr = first([(HEVC_HDR, 1, true), (AV1_HDR, 2, true), (0, 0, true)]);
    sdr.into_iter().chain(hdr).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "8.0.2 GPU 1.2";

    #[test]
    fn only_the_second_rehearsal_that_never_ended_is_the_last() {
        assert_eq!(unfinished(None, KEY), 0);
        // The host was killed, or the power went, once.
        let first = note(KEY, 1);
        assert!(unfinished(Some(&first), KEY) < TRIES);
        let second = note(KEY, unfinished(Some(&first), KEY) + 1);
        assert!(unfinished(Some(&second), KEY) >= TRIES);
        // A new driver, or a new host, may have fixed it.
        assert_eq!(unfinished(Some(&second), "8.0.2 GPU 1.3"), 0);
        assert_eq!(unfinished(Some(&second), "8.0.3 GPU 1.2"), 0);
    }

    #[test]
    fn a_host_that_stops_in_good_order_counts_nothing_unless_the_driver_hangs() {
        let ran = std::time::Duration::from_secs;
        assert_eq!(after_stop(0, ran(6)), 0);
        assert_eq!(after_stop(1, ran(6)), 1);
        assert_eq!(after_stop(0, ran(300)), 1);
        assert!(after_stop(1, ran(300)) >= TRIES);
    }

    #[test]
    fn a_note_torn_by_a_crash_still_stops_it() {
        let whole = note(KEY, 1);
        for torn in [
            "",
            "\0\0\0\0",
            TITLE,
            &whole[..10],
            &whole[..whole.len() - 1],
        ] {
            assert_eq!(unfinished(Some(torn), KEY), TRIES, "{torn:?}");
        }
    }

    #[test]
    fn a_lost_gpu_or_a_hanging_encoder_ends_the_sequence_and_blocks_the_driver() {
        for ended in [Ended::DeviceLost, Ended::NoPicture] {
            assert!(
                !ended.goes_on() && ended.unfinished(0) == TRIES,
                "{ended:?}"
            );
        }
        // Refused is no reason to block, but also none to ask the driver for more.
        assert!(!Ended::Refused.goes_on() && Ended::Refused.unfinished(1) == 0);
        assert!(!Ended::Stopped.goes_on() && Ended::Stopped.unfinished(1) == 1);
        assert!(Ended::Encoded.goes_on() && Ended::Encoded.unfinished(1) == 0);
    }

    #[test]
    fn each_bit_depth_is_rehearsed_with_a_codec_the_gpu_has() {
        assert_eq!(streams(0x3_0301), [(1, false), (1, true)]);
        assert_eq!(streams(0x1), [(0, false)]);
        assert_eq!(streams(0x3_0000), [(2, false), (2, true)]);
        // Only PyroWave, or nothing.
        assert!(streams(0x0780_0000).is_empty());
        assert!(streams(0).is_empty());
    }
}
