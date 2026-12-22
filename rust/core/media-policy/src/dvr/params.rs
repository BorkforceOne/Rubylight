//! Codec parameter sets a keyframe carries in band (H.264 SPS/PPS, HEVC VPS/SPS/PPS, the
//! AV1 sequence header): extraction, completeness, and the config identity that splits
//! ring epochs and recording parts.

use super::{VideoCodec, av1, nal};
use std::borrow::Cow;

/// The parameter sets of one access unit, in stream order without duplicates.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ParamSets {
    pub vps: Vec<Vec<u8>>,
    pub sps: Vec<Vec<u8>>,
    pub pps: Vec<Vec<u8>>,
    /// The AV1 sequence header OBU, with its size field set.
    pub sequence_header: Option<Vec<u8>>,
}

impl ParamSets {
    pub fn from_frame(codec: VideoCodec, data: &[u8]) -> Self {
        let mut sets = Self::default();
        match codec {
            VideoCodec::H264 => {
                for unit in nal::units(data) {
                    match nal::h264_type(unit) {
                        Some(nal::H264_SPS) => push_unique(&mut sets.sps, unit),
                        Some(nal::H264_PPS) => push_unique(&mut sets.pps, unit),
                        _ => {}
                    }
                }
            }
            VideoCodec::Hevc => {
                for unit in nal::units(data) {
                    match nal::hevc_type(unit) {
                        Some(nal::HEVC_VPS) => push_unique(&mut sets.vps, unit),
                        Some(nal::HEVC_SPS) => push_unique(&mut sets.sps, unit),
                        Some(nal::HEVC_PPS) => push_unique(&mut sets.pps, unit),
                        _ => {}
                    }
                }
            }
            VideoCodec::Av1 => {
                sets.sequence_header = av1::obus(data)
                    .find(|obu| obu.kind == av1::OBU_SEQUENCE_HEADER)
                    .map(|obu| obu.sized());
            }
        }
        sets
    }

    /// An incomplete keyframe continues its codec epoch. For the common single-set
    /// case, compare in place, including any late parameter sets after the slices.
    /// Multiple distinct sets retain the ordered, de-duplicated extraction above.
    pub(super) fn for_keyframe<'a>(
        codec: VideoCodec,
        data: &[u8],
        current: Option<&'a Self>,
    ) -> Option<Cow<'a, Self>> {
        let current = current.filter(|sets| sets.is_complete(codec));
        if let Some(known) = current {
            let same = match codec {
                VideoCodec::H264 if known.sps.len() == 1 && known.pps.len() == 1 => {
                    nal::units(data).all(|unit| match nal::h264_type(unit) {
                        Some(nal::H264_SPS) => unit == known.sps[0],
                        Some(nal::H264_PPS) => unit == known.pps[0],
                        _ => true,
                    })
                }
                VideoCodec::Hevc
                    if known.vps.len() == 1 && known.sps.len() == 1 && known.pps.len() == 1 =>
                {
                    nal::units(data).all(|unit| match nal::hevc_type(unit) {
                        Some(nal::HEVC_VPS) => unit == known.vps[0],
                        Some(nal::HEVC_SPS) => unit == known.sps[0],
                        Some(nal::HEVC_PPS) => unit == known.pps[0],
                        _ => true,
                    })
                }
                VideoCodec::Av1 => av1::obus(data)
                    .find(|obu| obu.kind == av1::OBU_SEQUENCE_HEADER)
                    .is_none_or(|obu| {
                        obu.sized_range(data).map(|range| &data[range])
                            == known.sequence_header.as_deref()
                    }),
                _ => false,
            };
            if same {
                return Some(Cow::Borrowed(known));
            }
        }
        let sets = Self::from_frame(codec, data);
        if sets.is_complete(codec) {
            Some(Cow::Owned(sets))
        } else {
            current.map(Cow::Borrowed)
        }
    }

    pub fn is_empty(&self) -> bool {
        self.vps.is_empty()
            && self.sps.is_empty()
            && self.pps.is_empty()
            && self.sequence_header.is_none()
    }

    /// Whether these sets alone describe the codec configuration of an MP4 track.
    pub fn is_complete(&self, codec: VideoCodec) -> bool {
        match codec {
            VideoCodec::H264 => !self.sps.is_empty() && !self.pps.is_empty(),
            VideoCodec::Hevc => {
                !self.vps.is_empty() && !self.sps.is_empty() && !self.pps.is_empty()
            }
            VideoCodec::Av1 => self.sequence_header.is_some(),
        }
    }
}

fn push_unique(list: &mut Vec<Vec<u8>>, unit: &[u8]) {
    if !list.iter().any(|known| known.as_slice() == unit) {
        list.push(unit.to_vec());
    }
}
