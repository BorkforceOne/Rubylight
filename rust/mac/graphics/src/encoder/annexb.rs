//! VideoToolbox's sample buffers as the Annex B stream clients decode.

use super::plan::Codec;
use anyhow::{Context, Result, ensure};
use butterpollo_media_policy::frame_pool;
use objc2_core_foundation::{CFBoolean, CFDictionary, CFString, CFType};
use objc2_core_media::{
    CMFormatDescription, CMSampleBuffer, CMVideoFormatDescriptionGetH264ParameterSetAtIndex,
    CMVideoFormatDescriptionGetHEVCParameterSetAtIndex, kCMSampleAttachmentKey_NotSync,
};
use std::ptr::{NonNull, null};

const START: [u8; 4] = [0, 0, 0, 1];

pub(super) struct Picture {
    pub bytes: Vec<u8>,
    pub keyframe: bool,
}

pub(super) fn picture(sample: &CMSampleBuffer, codec: Codec) -> Result<Picture> {
    let keyframe = keyframe(sample);
    // SAFETY: `sample` is a live sample buffer; both getters retain what they return.
    let (data, format) = unsafe { (sample.data_buffer(), sample.format_description()) };
    let data = data.context("the encoder gave a picture without data")?;
    // SAFETY: `data` is a live block buffer.
    let length = unsafe { data.data_length() };
    ensure!(length > 0, "the encoder gave an empty picture");
    let sets = if keyframe {
        parameter_sets(
            &*format.context("the encoder gave a keyframe without its format")?,
            codec,
        )?
    } else {
        Vec::new()
    };
    let head: usize = sets.iter().map(|set| START.len() + set.len()).sum();
    let mut bytes = frame_pool::take(head + length);
    for set in &sets {
        bytes.extend_from_slice(&START);
        bytes.extend_from_slice(set);
    }
    let at = bytes.as_mut_ptr().wrapping_add(head);
    // SAFETY: `take` reserved `head + length` bytes, of which `head` are written, and the copy
    // writes exactly `length` more. They count as part of the vector only once it succeeded.
    unsafe {
        let to = NonNull::new(at.cast()).context("no memory for a picture")?;
        super::failure::check(
            data.copy_data_bytes(0, length, to),
            "an encoded picture could not be read",
        )?;
        bytes.set_len(head + length);
    }
    start_codes(&mut bytes[head..])?;
    Ok(Picture { bytes, keyframe })
}

/// Turns the four-byte length before each unit into a start code.
fn start_codes(units: &mut [u8]) -> Result<()> {
    let mut at = 0;
    while at < units.len() {
        let length = units
            .get(at..at + START.len())
            .and_then(|length| <[u8; 4]>::try_from(length).ok())
            .context("the encoder cut a picture short")?;
        units[at..at + START.len()].copy_from_slice(&START);
        at = (u32::from_be_bytes(length) as usize)
            .checked_add(at + START.len())
            .filter(|&end| end <= units.len())
            .context("the encoder cut a picture short")?;
    }
    Ok(())
}

/// A sample is a keyframe unless its attachments say otherwise.
fn keyframe(sample: &CMSampleBuffer) -> bool {
    // SAFETY: `sample` is live. The array holds one dictionary for each sample, with strings as
    // keys, as CMSampleBuffer.h documents; the borrowed values end before the array does.
    unsafe {
        let Some(all) = sample.sample_attachments_array(false) else {
            return true;
        };
        if all.count() == 0 {
            return true;
        }
        let Some(first) = all
            .value_at_index(0)
            .cast::<CFDictionary<CFString, CFType>>()
            .as_ref()
        else {
            return true;
        };
        !first
            .get(kCMSampleAttachmentKey_NotSync)
            .and_then(|value| value.downcast::<CFBoolean>().ok())
            .is_some_and(|value| value.as_bool())
    }
}

fn parameter_sets(format: &CMFormatDescription, codec: Codec) -> Result<Vec<Vec<u8>>> {
    let read = |index: usize| -> Result<(Vec<u8>, usize)> {
        let (mut bytes, mut size, mut count, mut length) = (null(), 0, 0, 0);
        // SAFETY: Every out pointer is a live local of the type the function writes.
        let status = unsafe {
            match codec {
                Codec::H264 => CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                    format,
                    index,
                    &mut bytes,
                    &mut size,
                    &mut count,
                    &mut length,
                ),
                Codec::Hevc => CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(
                    format,
                    index,
                    &mut bytes,
                    &mut size,
                    &mut count,
                    &mut length,
                ),
            }
        };
        super::failure::check(status, "the video's parameter sets could not be read")?;
        ensure!(length == 4, "unexpected {length}-byte unit lengths");
        ensure!(!bytes.is_null() && size > 0, "an empty parameter set");
        // SAFETY: The set belongs to `format`, which outlives this copy.
        Ok((
            unsafe { std::slice::from_raw_parts(bytes, size) }.to_vec(),
            count,
        ))
    };
    let (first, count) = read(0)?;
    let mut sets = vec![first];
    for index in 1..count {
        sets.push(read(index)?.0);
    }
    Ok(sets)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_lengths_become_start_codes() {
        let mut units = vec![0, 0, 0, 2, 0x65, 9, 0, 0, 0, 1, 0x41];
        start_codes(&mut units).unwrap();
        assert_eq!(units, [0, 0, 0, 1, 0x65, 9, 0, 0, 0, 1, 0x41]);
        assert!(start_codes(&mut [0, 0, 0, 9, 1]).is_err());
        assert!(start_codes(&mut [0, 0]).is_err());
    }
}
