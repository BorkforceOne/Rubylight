//! First HEVC picture headers and how much of its bitrate the encoder really uses.
//!
//! At a constant bitrate Intel's encoder fills up what a picture leaves over with zero bytes, and
//! the host removes them before sending. A stream can show 60 Mbps while its pictures use two. A
//! driver may also run at another rate than the one it was opened with. Neither shows elsewhere.

use butterpollo_media_policy::{dvr::nal, rtsp::Negotiated};

/// Inspect the first picture after reference repair, without logging any picture data.
pub(super) fn hevc_start(bytes: &[u8], stream: &Negotiated) {
    let mut vps = false;
    let mut pps = false;
    let mut sps = None;
    let mut slice = None;
    let mut prefix = [(0u8, 0usize); 8];
    let mut count = 0;
    let mut slice_offset = None;
    let mut first_segment = None;
    for unit in nal::units(bytes) {
        let Some(kind) = nal::hevc_type(unit) else {
            continue;
        };
        let offset = unit.as_ptr().addr() - bytes.as_ptr().addr();
        if let Some(slot) = prefix.get_mut(count) {
            *slot = (kind, offset);
            count += 1;
        }
        match kind {
            nal::HEVC_VPS => vps = true,
            nal::HEVC_PPS => pps = true,
            nal::HEVC_SPS => sps = nal::hevc_sps(unit),
            0..=31 => {
                slice = Some(kind);
                slice_offset = Some(offset);
                first_segment = unit.get(2).map(|byte| byte & 0x80 != 0);
                break;
            }
            _ => {}
        }
    }
    tracing::info!(
        vps,
        pps,
        ?slice,
        ?slice_offset,
        ?first_segment,
        nal_type_offsets = ?&prefix[..count],
        payload_bytes = bytes.len(),
        first_packet_bytes = first_packet_bytes(stream),
        gf16 = stream.fec_gf16,
        ?sps,
        "Intel Quick Sync first HEVC picture"
    );
}

/// Access-unit bytes that fit before the first packet boundary, excluding the frame header.
fn first_packet_bytes(stream: &Negotiated) -> usize {
    let shard = if stream.fec_gf16 {
        butterpollo_media_policy::fec_gf16::slice_bytes(stream.packet_size).unwrap_or(0)
    } else {
        stream.packet_size.saturating_sub(16)
    };
    shard.saturating_sub(butterpollo_media_policy::pyrowave::frame_header_bytes(
        stream.capture_timing,
    ))
}

const SECONDS: u32 = 10;

#[derive(Default)]
pub(super) struct Usage {
    pictures: u32,
    /// Bytes the encoder wrote, and those of them that are picture.
    written: u64,
    real: u64,
    told: bool,
    sampled_windows: u8,
    new_pictures: u32,
    samples: u32,
    peak_qp: u16,
    panic_reports: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Far {
    pub(super) written_kbps: u32,
    pub(super) picture_kbps: u32,
}

impl Usage {
    /// The encoder opened again. The line comes once a stream all the same.
    pub(super) fn begin(&mut self) {
        *self = Self {
            told: self.told,
            sampled_windows: self.sampled_windows,
            ..Self::default()
        };
    }

    /// Bound driver reports even when the stream stays close to its rate.
    fn sampling(&self) -> bool {
        !self.told && self.sampled_windows < 3
    }

    /// Skip the opening keyframe and sample one in 32 new pictures.
    pub(super) fn sample_due(&self) -> bool {
        self.sampling() && self.new_pictures % 32 == 1
    }

    #[cfg(test)]
    pub(super) fn samples(&self) -> u32 {
        self.samples
    }

    pub(super) fn av1(
        &mut self,
        repeat: bool,
        report: Option<&butterpollo_win_abi::qsv::mfxExtAVCEncodedFrameInfo>,
    ) {
        if !self.sampling() || repeat {
            return;
        }
        self.new_pictures += 1;
        if let Some(report) = report {
            self.samples += 1;
            self.peak_qp = self.peak_qp.max(report.QP);
            self.panic_reports += u32::from(report.BRCPanicMode != 0);
        }
    }

    /// The unpadded size for stall and blur checks and an optional bitrate warning.
    /// The checks still need the size after the stream has logged its warning.
    pub(super) fn picture(
        &mut self,
        bytes: &[u8],
        coded: &Negotiated,
        applied_kbps: u32,
    ) -> (usize, Option<Far>) {
        let real = without_padding(bytes);
        if self.told {
            return (real, None);
        }
        self.pictures += 1;
        self.written += bytes.len() as u64;
        self.real += real as u64;
        let pictures = SECONDS * coded.fps_millihz().div_ceil(1000).max(1);
        if self.pictures < pictures {
            return (real, None);
        }
        let kbps = |bytes: u64| {
            let bits = bytes * 8 * u64::from(coded.fps_millihz());
            (bits / (u64::from(pictures) * 1_000_000)) as u32
        };
        let (written_kbps, picture_kbps) = (kbps(self.written), kbps(self.real));
        let shows_something =
            self.real * 1000 >= u64::from(pictures) * u64::from(coded.width * coded.height);
        let (applied, written) = (u64::from(applied_kbps), u64::from(written_kbps));
        let another_rate = written * 4 > applied * 5;
        let unused = shows_something && u64::from(picture_kbps) * 2 < applied;
        if coded.codec == 2 && self.sampling() {
            self.sampled_windows += 1;
            tracing::info!(
                bitrate_kbps = applied_kbps,
                written_kbps,
                without_padding_kbps = picture_kbps,
                pictures,
                new_pictures = self.new_pictures,
                reports = self.samples,
                peak_qp = self.peak_qp,
                panic_reports = self.panic_reports,
                "Intel Quick Sync AV1 bitrate sample"
            );
        }
        self.told = another_rate || unused;
        self.begin();
        let far = self.told.then_some(Far {
            written_kbps,
            picture_kbps,
        });
        (real, far)
    }
}

/// How long the picture is without the zero bytes after it. None ends in one itself.
fn without_padding(bytes: &[u8]) -> usize {
    if bytes.last().is_some_and(|&byte| byte != 0) {
        return bytes.len();
    }
    // A mostly static desktop can have tens of KiB of padding. Skip it in
    // large blocks, then narrow the final search to fewer than 16 bytes.
    let mut rest = bytes;
    while let Some(prefix) = rest.strip_suffix(&[0; 512]) {
        rest = prefix;
    }
    while let Some(prefix) = rest.strip_suffix(&[0; 16]) {
        rest = prefix;
    }
    rest.iter()
        .rposition(|&byte| byte != 0)
        .map_or(0, |last| last + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream() -> Negotiated {
        Negotiated {
            width: 854,
            height: 480,
            fps: 60,
            ..Default::default()
        }
    }

    #[test]
    fn hevc_start_tracks_the_first_packet_boundary() {
        let mut coded = Negotiated {
            codec: 1,
            packet_size: 1392,
            ..stream()
        };
        assert_eq!(first_packet_bytes(&coded), 1368);
        coded.capture_timing = true;
        assert_eq!(first_packet_bytes(&coded), 1360);
        coded.fec_gf16 = true;
        assert_eq!(first_packet_bytes(&coded), 1352);
    }

    fn written(real: usize, all: usize) -> Vec<u8> {
        let mut bytes = vec![7; real];
        bytes.resize(all, 0);
        bytes
    }

    /// The pictures of one stream until a line comes, at most a minute.
    fn told(usage: &mut Usage, bytes: &[u8], kbps: u32) -> Option<(u32, Far)> {
        (1..=3600).find_map(|picture| Some((picture, usage.picture(bytes, &stream(), kbps).1?)))
    }

    #[test]
    fn a_stream_far_from_its_bitrate_is_told_once() {
        let far = |written_kbps, picture_kbps| Far {
            written_kbps,
            picture_kbps,
        };
        for (real, all, kbps, line) in [
            // 854x480 at 20 Mbps with a buffer of two pictures: 5 % picture, the rest padding.
            (2_100, 41_666, 20_000, Some(far(19_999, 1_008))),
            // As it should be, with little and with no padding.
            (30_000, 41_666, 20_000, None),
            (41_666, 41_666, 20_000, None),
            // A driver that goes on at 63 Mbps, or at 4.8.
            (120_000, 131_250, 15_000, Some(far(63_000, 57_600))),
            (9_000, 10_000, 63_000, Some(far(4_800, 4_320))),
            // A still desktop, padded or not.
            (90, 41_666, 20_000, None),
            (90, 90, 20_000, None),
        ] {
            let mut usage = Usage::default();
            let bytes = written(real, all);
            let case = format!("{real} of {all} at {kbps}");
            let line = line.map(|line| (600, line));
            assert_eq!(told(&mut usage, &bytes, kbps), line, "{case}");
            usage.begin();
            if line.is_some() {
                assert_eq!(usage.picture(&bytes, &stream(), kbps), (real, None));
                assert_eq!(told(&mut usage, &bytes, kbps), None, "{case}");
            }
        }
    }

    #[test]
    fn a_new_encoder_starts_to_count_again() {
        let mut usage = Usage::default();
        let bytes = written(2_100, 41_666);
        for _ in 0..599 {
            assert_eq!(usage.picture(&bytes, &stream(), 20_000), (2_100, None));
        }
        usage.begin();
        assert_eq!(told(&mut usage, &bytes, 20_000).unwrap().0, 600);
    }

    #[test]
    fn av1_repeats_do_not_advance_the_sample_and_reports_stop_after_three_windows() {
        let coded = Negotiated {
            codec: 2,
            ..stream()
        };
        let mut usage = Usage::default();
        let bytes = written(1000, 1000);
        for _ in 0..3 {
            usage.av1(false, None);
            usage.picture(&bytes, &coded, 480);
            assert!(usage.sample_due());
            for _ in 1..600 {
                usage.av1(true, None);
                assert!(usage.sample_due());
                usage.picture(&bytes, &coded, 480);
            }
        }
        usage.av1(false, None);
        assert!(!usage.sample_due());
        usage.begin();
        usage.av1(false, None);
        assert!(!usage.sample_due());
    }

    #[test]
    fn padding_across_blocks_keeps_the_last_nonzero_byte() {
        for real in [0, 1, 15, 16, 17, 511, 512, 513] {
            for zeros in [0, 1, 15, 16, 17, 511, 512, 513, 1_024, 40_000] {
                assert_eq!(without_padding(&written(real, real + zeros)), real);
            }
        }
    }

    #[test]
    fn padding_is_the_zero_bytes_at_the_end() {
        for (real, all) in [(0, 0), (0, 40), (1, 1), (1, 16), (17, 64), (33, 33)] {
            assert_eq!(without_padding(&written(real, all)), real, "{all}");
        }
        assert_eq!(without_padding(&[0, 0, 1, 0, 5, 0, 0]), 5);
    }
}
