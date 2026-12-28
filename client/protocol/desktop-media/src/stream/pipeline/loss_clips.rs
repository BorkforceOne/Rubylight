//! Closed GOPs for hardware checks. Frame numbers here start at zero.
use crate::media::Codec;
use nightjar_core::video::{Frame, VideoConfig, VideoEvent, VideoReceiver};

pub(super) const H264_X264: &[u8] =
    include_bytes!("../../../tests/fixtures/evidence/h264-x264.mp4");
pub(super) const HEVC_X265: &[u8] =
    include_bytes!("../../../tests/fixtures/evidence/hevc-x265.mp4");
pub(super) const H264_AMF: &[u8] = include_bytes!("../../../tests/fixtures/evidence/h264-amf.mp4");
pub(super) const H264_SLICES: &[u8] =
    include_bytes!("../../../tests/fixtures/evidence/h264-slices.mp4");
pub(super) const HEVC_AMF: &[u8] = include_bytes!("../../../tests/fixtures/evidence/hevc-amf.mp4");

pub(super) fn clips() -> [(&'static str, Codec, &'static [u8]); 5] {
    [
        ("h264-x264", Codec::H264, H264_X264),
        ("hevc-x265", Codec::Hevc, HEVC_X265),
        ("h264-slices", Codec::H264, H264_SLICES),
        ("h264-amf", Codec::H264, H264_AMF),
        ("hevc-amf", Codec::Hevc, HEVC_AMF),
    ]
}

/// Feeds `samples` as single-block host packets without parity. This builds genuine padded
/// Frames, with the same parameter-set handling as a live stream.
pub(super) fn stream_frames(
    format: u32,
    samples: &[&Vec<u8>],
    is_idr: impl Fn(usize) -> bool,
) -> Vec<Frame> {
    // The bundled HEVC prefix SEI spans packets, so the IDR arrives in a later packet.
    const PAYLOAD: usize = 1024 - 16;
    let mut receiver = VideoReceiver::new(VideoConfig {
        format,
        packet_size: PAYLOAD + 16,
        app_version: [7, 1, 431, -1],
        rfi: false,
        pyrowave_records: false,
        colorspace: nightjar_core::video::COLORSPACE_REC_709,
        encryption_key: None,
        early_chunks: false,
        capture_timing: false,
    });
    let mut sequence = 0u32;
    let mut events = Vec::new();
    for (index, sample) in samples.iter().enumerate() {
        let number = index as u32 + 1;
        let mut data = vec![1, 0, 0, if is_idr(index) { 2 } else { 1 }];
        let last = (sample.len() + 7) % PAYLOAD + 1;
        data.extend_from_slice(&(last as u16).to_le_bytes());
        data.extend_from_slice(&[0, 0]);
        data.extend_from_slice(sample);
        let count = data.len().div_ceil(PAYLOAD);
        for (i, chunk) in data.chunks(PAYLOAD).enumerate() {
            let mut packet = [0u8; PAYLOAD + 32];
            packet[0] = 0x90;
            packet[2..4].copy_from_slice(&(sequence as u16).to_be_bytes());
            packet[4..8].copy_from_slice(&(number * 1500).to_be_bytes());
            packet[16..20].copy_from_slice(&(sequence << 8).to_le_bytes());
            packet[20..24].copy_from_slice(&number.to_le_bytes());
            packet[24] = 1 | if i == 0 { 4 } else { 0 } | if i + 1 == count { 2 } else { 0 };
            packet[26] = 0x10;
            let fec = ((i as u32) << 12) | ((count as u32) << 22);
            packet[28..32].copy_from_slice(&fec.to_le_bytes());
            packet[32..32 + chunk.len()].copy_from_slice(chunk);
            receiver.receive(&packet, 1_000_000 + u64::from(number) * 16_667, &mut events);
            sequence += 1;
        }
    }
    let frames: Vec<_> = events
        .into_iter()
        .filter_map(|event| match event {
            VideoEvent::Frame(frame) => Some(frame),
            _ => None,
        })
        .collect();
    assert_eq!(frames.len(), samples.len());
    frames
}

/// Simulate the receiver withholding a broken GOP up to the next surviving IDR.
pub(super) fn patterns() -> impl Iterator<Item = (&'static str, Vec<usize>)> {
    [
        ("clean", 0..0, None),
        ("one P", 5..6, None),
        ("five", 3..8, None),
        ("thirty", 3..33, None),
        ("two bursts 100 ms apart", 3..6, Some(9..12)),
        ("before IDR", 19..20, None),
        ("lost IDR", 20..21, None),
        ("lost first", 0..1, None),
        ("lost recovery", 5..6, Some(20..21)),
    ]
    .into_iter()
    .map(|(name, gap, second)| {
        let mut waiting = false;
        let kept = (0..60)
            .filter(|index| {
                if gap.contains(index) || second.as_ref().is_some_and(|other| other.contains(index))
                {
                    waiting = true;
                } else if index % 20 == 0 {
                    waiting = false;
                }
                !waiting
            })
            .collect();
        (name, kept)
    })
}

/// Host AMF's unmodified decode order and the actual rewritten stream after two repairs.
pub(super) fn host_pairs() -> [(Codec, &'static [u8], &'static [u8]); 2] {
    [
        (
            Codec::H264,
            include_bytes!("../../../tests/fixtures/evidence/h264-host-full.mp4"),
            include_bytes!("../../../tests/fixtures/evidence/h264-host-wire.mp4"),
        ),
        (
            Codec::Hevc,
            include_bytes!("../../../tests/fixtures/evidence/hevc-host-full.mp4"),
            include_bytes!("../../../tests/fixtures/evidence/hevc-host-wire.mp4"),
        ),
    ]
}

pub(super) fn survivors() -> impl Iterator<Item = usize> {
    (0..64).filter(|index| !matches!(index, 5..=8 | 17..=20))
}
