//! When the host may rehearse a stream's encoder after its startup probe. The rehearsal runs the
//! graphics driver's conversion and encoder once, so a driver that fails there could take the
//! host, the GPU or Windows down at every start. A note on disk breaks that circle: it is written
//! before the rehearsal and removed only when that ended well. One that is still there at the next
//! start turns the rehearsal off for the same driver and host version. The first stream then
//! waits for the driver as it did without a rehearsal, and nothing else is lost.

/// First line of the note, to tell a whole one from what a crash left of it.
const TITLE: &str = "encoder rehearsal did not end well with:";

/// The note to keep on disk while rehearsing with `key`: host version, GPU and driver.
pub fn note(key: &str) -> String {
    format!("{TITLE}\n{key}")
}

/// Whether to rehearse with `key`, given the note `found`. A note for another driver or host
/// version is out of date; one that cannot be read counts as this driver's.
pub fn allowed(found: Option<&str>, key: &str) -> bool {
    found.is_none_or(|found| {
        found
            .strip_prefix(TITLE)
            .and_then(|rest| rest.strip_prefix('\n'))
            .is_some_and(|noted| noted != key)
    })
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
    /// Whether the note stays, so that this driver is not asked again at the next start.
    pub fn keeps_note(self) -> bool {
        matches!(self, Self::NoPicture | Self::DeviceLost)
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
    fn a_rehearsal_that_never_ended_is_not_tried_again() {
        assert!(allowed(None, KEY));
        assert!(!allowed(Some(&note(KEY)), KEY));
        // A new driver, or a new host, may have fixed it.
        assert!(allowed(Some(&note(KEY)), "8.0.2 GPU 1.3"));
        assert!(allowed(Some(&note(KEY)), "8.0.3 GPU 1.2"));
    }

    #[test]
    fn a_note_torn_by_a_crash_still_stops_it() {
        let whole = note(KEY);
        for torn in ["", "\0\0\0\0", TITLE, &whole[..10]] {
            assert!(!allowed(Some(torn), KEY), "{torn:?}");
        }
    }

    #[test]
    fn a_lost_gpu_or_a_hanging_encoder_ends_the_sequence_and_blocks_the_driver() {
        for ended in [Ended::DeviceLost, Ended::NoPicture] {
            assert!(!ended.goes_on() && ended.keeps_note(), "{ended:?}");
        }
        // Refused is no reason to block, but also none to ask the driver for more.
        assert!(!Ended::Refused.goes_on() && !Ended::Refused.keeps_note());
        assert!(!Ended::Stopped.goes_on() && !Ended::Stopped.keeps_note());
        assert!(Ended::Encoded.goes_on() && !Ended::Encoded.keeps_note());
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
