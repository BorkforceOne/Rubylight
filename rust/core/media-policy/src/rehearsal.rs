//! When the host may rehearse a stream's encoder after its startup probe. The rehearsal runs the
//! graphics driver's conversion and encoder once, so a driver that fails there could take the
//! host, the GPU or Windows down at every start. A note on disk breaks that circle: it counts a
//! rehearsal before it begins, and is taken back when that ended well or the host stopped in good
//! order. [`TRIES`] in a row that did not end turn the rehearsal off for the same driver and host
//! version; one alone can be a power cut. So do [`TRIES_IN_ALL`] with good ones between them: a
//! driver that fails now and then. A driver seen to fail turns it off at once. The first stream
//! then waits for the driver as it did without a rehearsal, and nothing else is lost.

/// First line of the note, to tell a whole one from what a crash left of it.
const TITLE: &str = "encoder rehearsal did not end well with:";
/// Its last words, for the same reason.
const END: &str = " in all";

/// Rehearsals in a row that may be left without an end before there is no other.
const TRIES: u32 = 2;
/// The same with one driver and host version in all.
const TRIES_IN_ALL: u32 = 4;
/// A rehearsal that still runs after this long hangs in the driver. All of it took 5.7 s at the
/// most, and [`Ended::NoPicture`] comes after five more.
const HANGS: std::time::Duration = std::time::Duration::from_secs(60);

/// Rehearsals with one driver and host version that did not end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unfinished {
    in_a_row: u32,
    in_all: u32,
}

impl Unfinished {
    /// No other rehearsal with this driver.
    const OFF: Self = Self {
        in_a_row: TRIES,
        in_all: TRIES_IN_ALL,
    };
    /// Whether there may be another rehearsal.
    pub fn allows_another(self) -> bool {
        self.in_a_row < TRIES && self.in_all < TRIES_IN_ALL
    }
    /// Whether there is nothing to note.
    pub fn is_none(self) -> bool {
        self == Self::default()
    }
    /// With the rehearsal about to begin.
    pub fn and_one(self) -> Self {
        Self {
            in_a_row: self.in_a_row.saturating_add(1),
            in_all: self.in_all.saturating_add(1),
        }
    }
    /// By the note `found`. One for another `key` is out of date; one that cannot be read allows
    /// no other rehearsal.
    pub fn read(found: Option<&str>, key: &str) -> Self {
        let Some(found) = found else {
            return Self::default();
        };
        let noted = found
            .strip_prefix(TITLE)
            .and_then(|rest| rest.strip_prefix('\n'))
            .and_then(|rest| rest.strip_suffix(END))
            .and_then(|rest| rest.rsplit_once("\nunfinished: "))
            .and_then(|(noted, counts)| {
                let (in_a_row, in_all) = counts.split_once(" in a row, ")?;
                let (in_a_row, in_all) = (in_a_row.parse().ok()?, in_all.parse().ok()?);
                Some((noted, Self { in_a_row, in_all }))
            });
        match noted {
            Some((noted, _)) if noted != key => Self::default(),
            Some((_, unfinished)) => unfinished,
            None => Self::OFF,
        }
    }
    /// The note to keep on disk with `key`: host version, GPU and driver.
    pub fn note(self, key: &str) -> String {
        let Self { in_a_row, in_all } = self;
        format!("{TITLE}\n{key}\nunfinished: {in_a_row} in a row, {in_all}{END}")
    }
    /// After the host stopped in good order while a rehearsal ran for `ran`, with `self` before
    /// it. The driver was only busy, unless it hangs.
    pub fn after_stop(self, ran: std::time::Duration) -> Self {
        if ran >= HANGS { self.and_one() } else { self }
    }
    /// After a rehearsal that `ended`, with `self` before it.
    pub fn after(self, ended: Ended) -> Self {
        match ended {
            Ended::NoPicture | Ended::DeviceLost => Self::OFF,
            // It proved nothing.
            Ended::Stopped => self,
            Ended::Encoded | Ended::Refused => Self {
                in_a_row: 0,
                ..self
            },
        }
    }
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

    fn times(in_a_row: u32, in_all: u32) -> Unfinished {
        Unfinished { in_a_row, in_all }
    }

    #[test]
    fn only_the_second_rehearsal_that_never_ended_is_the_last() {
        let none = Unfinished::read(None, KEY);
        assert!(none.is_none() && none.allows_another());
        // The host was killed, or the power went, once.
        let first = Unfinished::read(Some(&none.and_one().note(KEY)), KEY);
        assert_eq!(first, times(1, 1));
        assert!(first.allows_another());
        let second = first.and_one().note(KEY);
        assert!(!Unfinished::read(Some(&second), KEY).allows_another());
        // A new driver, or a new host, may have fixed it.
        for other in ["8.0.2 GPU 1.3", "8.0.3 GPU 1.2"] {
            assert!(Unfinished::read(Some(&second), other).is_none());
        }
    }

    #[test]
    fn a_driver_that_fails_now_and_then_is_left_alone_after_a_few_times() {
        let mut unfinished = Unfinished::default();
        let mut crashes = 0;
        while unfinished.allows_another() {
            unfinished = unfinished.and_one();
            crashes += 1;
            // The next start goes well.
            for ended in [Ended::Encoded, Ended::Refused] {
                unfinished = unfinished.after(ended);
            }
        }
        assert_eq!(crashes, TRIES_IN_ALL);
    }

    #[test]
    fn a_host_that_stops_in_good_order_counts_nothing_unless_the_driver_hangs() {
        let ran = std::time::Duration::from_secs;
        assert!(times(0, 0).after_stop(ran(6)).is_none());
        assert_eq!(times(1, 1).after_stop(ran(6)), times(1, 1));
        assert_eq!(times(0, 0).after_stop(ran(300)), times(1, 1));
        assert!(!times(1, 1).after_stop(ran(300)).allows_another());
    }

    #[test]
    fn a_note_torn_by_a_crash_still_stops_it() {
        let whole = times(1, 1).note(KEY);
        assert!(Unfinished::read(Some(&whole), KEY).allows_another());
        for torn in ["", "\0\0\0\0", TITLE]
            .into_iter()
            .chain((1..whole.len()).map(|end| &whole[..end]))
        {
            assert_eq!(
                Unfinished::read(Some(torn), KEY),
                Unfinished::OFF,
                "{torn:?}"
            );
        }
    }

    #[test]
    fn a_lost_gpu_or_a_hanging_encoder_ends_the_sequence_and_blocks_the_driver() {
        for ended in [Ended::DeviceLost, Ended::NoPicture] {
            assert!(!ended.goes_on(), "{ended:?}");
            assert!(!times(0, 0).after(ended).allows_another(), "{ended:?}");
        }
        // Refused is no reason to block, but also none to ask the driver for more.
        assert!(!Ended::Refused.goes_on() && times(0, 0).after(Ended::Refused).is_none());
        assert!(!Ended::Stopped.goes_on() && times(1, 2).after(Ended::Stopped) == times(1, 2));
        assert!(Ended::Encoded.goes_on() && times(1, 2).after(Ended::Encoded) == times(0, 2));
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
