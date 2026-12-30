//! VideoToolbox's decoder, fed with exactly the bytes a client gets.
use super::*;
use block2::RcBlock;
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_media::*;
use objc2_core_video::*;
use objc2_video_toolbox::{VTDecodeFrameFlags, VTDecodeInfoFlags, VTDecompressionSession};
use std::{
    ptr::{NonNull, null, null_mut},
    sync::Mutex,
};

/// A decoded picture: luma, and interleaved chroma of half the size.
pub struct Yuv {
    pub width: usize,
    pub height: usize,
    pub luma: Vec<u8>,
    pub chroma: Vec<u8>,
}

impl Yuv {
    pub fn at(&self, x: usize, y: usize) -> [u8; 3] {
        let chroma = (y / 2) * self.width + (x / 2) * 2;
        [
            self.luma[y * self.width + x],
            self.chroma[chroma],
            self.chroma[chroma + 1],
        ]
    }
    /// The number that `pictures::numbered` drew.
    pub fn number(&self) -> u8 {
        (0..8).fold(0, |number, bit| {
            let x = (2 * bit + 1) * self.width / 16;
            number | u8::from(self.at(x, self.height / 2)[0] > 128) << bit
        })
    }
}

#[derive(Default)]
pub struct Decoder {
    session: Option<(
        CFRetained<VTDecompressionSession>,
        CFRetained<CMFormatDescription>,
    )>,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        if let Some((session, _)) = &self.session {
            // SAFETY: The session is live and used by nobody else.
            unsafe { session.invalidate() };
        }
    }
}

impl Decoder {
    pub fn decode(&mut self, codec: u8, full_range: bool, bytes: &[u8]) -> Yuv {
        let is_set = |unit: &&[u8]| {
            if codec == 0 {
                matches!(nal::h264_type(unit), Some(7 | 8))
            } else {
                matches!(nal::hevc_type(unit), Some(32..=34))
            }
        };
        let sets: Vec<&[u8]> = nal::units(bytes).filter(is_set).collect();
        if !sets.is_empty() {
            self.open(codec, full_range, &sets);
        }
        let mut sample = Vec::new();
        for unit in nal::units(bytes).filter(|unit| !is_set(unit)) {
            sample.extend_from_slice(&(unit.len() as u32).to_be_bytes());
            sample.extend_from_slice(unit);
        }
        self.run(&sample)
    }

    fn open(&mut self, codec: u8, full_range: bool, sets: &[&[u8]]) {
        let mut pointers: Vec<_> = sets
            .iter()
            .map(|set| NonNull::new(set.as_ptr().cast_mut()).unwrap())
            .collect();
        let mut sizes: Vec<_> = sets.iter().map(|set| set.len()).collect();
        let mut format: *const CMFormatDescription = null();
        // SAFETY: The arrays have `sets.len()` entries that outlive the call, which copies them.
        let status = unsafe {
            let (pointers, sizes) = (
                NonNull::new(pointers.as_mut_ptr()).unwrap(),
                NonNull::new(sizes.as_mut_ptr()).unwrap(),
            );
            let out = NonNull::from(&mut format);
            if codec == 0 {
                CMVideoFormatDescriptionCreateFromH264ParameterSets(
                    None,
                    sets.len(),
                    pointers,
                    sizes,
                    4,
                    out,
                )
            } else {
                CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                    None,
                    sets.len(),
                    pointers,
                    sizes,
                    4,
                    None,
                    out,
                )
            }
        };
        assert_eq!(status, 0, "the parameter sets are not valid");
        // SAFETY: The function returned a +1 reference.
        let format = unsafe { CFRetained::from_raw(NonNull::new(format.cast_mut()).unwrap()) };
        let kind = CFNumber::new_i64(i64::from(if full_range {
            kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
        } else {
            kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        }));
        let mut session = null_mut();
        // SAFETY: The attributes have the documented types; `session` receives a +1 reference.
        let session = unsafe {
            let attributes = CFDictionary::<CFString, CFType>::from_slices(
                &[kCVPixelBufferPixelFormatTypeKey],
                &[&kind],
            );
            let status = VTDecompressionSession::create(
                None,
                &format,
                None,
                Some(attributes.as_opaque()),
                null(),
                NonNull::from(&mut session),
            );
            assert_eq!(status, 0, "the decoder does not take the stream");
            CFRetained::from_raw(NonNull::new(session).unwrap())
        };
        if let Some((old, _)) = self.session.replace((session, format)) {
            // SAFETY: Nothing uses the old session any more.
            unsafe { old.invalidate() };
        }
    }

    fn run(&self, bytes: &[u8]) -> Yuv {
        let (session, format) = self
            .session
            .as_ref()
            .expect("no keyframe before this picture");
        let (mut block, mut sample) = (null_mut(), null_mut());
        // SAFETY: The block owns memory of `bytes.len()` bytes, which is filled before use.
        // Both objects are returned with a +1 reference.
        let sample = unsafe {
            let status = CMBlockBuffer::create_with_memory_block(
                None,
                null_mut(),
                bytes.len(),
                None,
                null(),
                0,
                bytes.len(),
                kCMBlockBufferAssureMemoryNowFlag,
                NonNull::from(&mut block),
            );
            assert_eq!(status, 0);
            let block = CFRetained::from_raw(NonNull::new(block).unwrap());
            let from = NonNull::new(bytes.as_ptr().cast_mut().cast()).unwrap();
            assert_eq!(
                CMBlockBuffer::replace_data_bytes(from, &block, 0, bytes.len()),
                0
            );
            let size = bytes.len();
            let status = CMSampleBuffer::create_ready(
                None,
                Some(&block),
                Some(format),
                1,
                0,
                null(),
                1,
                &size,
                NonNull::from(&mut sample),
            );
            assert_eq!(status, 0);
            CFRetained::from_raw(NonNull::new(sample).unwrap())
        };
        let decoded = Arc::new(Mutex::new(None));
        let to = decoded.clone();
        let handler = RcBlock::new(
            move |status: i32,
                  _: VTDecodeInfoFlags,
                  image: *mut CVImageBuffer,
                  _: CMTime,
                  _: CMTime| {
                // SAFETY: The image lives as long as this call, or is null after a failure.
                let image = unsafe { image.as_ref() };
                *to.lock().unwrap() = Some(match image {
                    Some(image) if status == 0 => Ok(read(image)),
                    _ => Err(status),
                });
            },
        );
        // SAFETY: Without flags the decoder calls the handler before it returns.
        let status = unsafe {
            session.decode_frame_with_output_handler(
                &sample,
                VTDecodeFrameFlags(0),
                null_mut(),
                RcBlock::as_ptr(&handler),
            )
        };
        assert_eq!(status, 0, "the decoder refused a picture");
        let decoded = decoded.lock().unwrap().take().expect("no decoded picture");
        decoded.expect("the picture could not be decoded")
    }
}

fn read(image: &CVPixelBuffer) -> Yuv {
    let (width, height) = (CVPixelBufferGetWidth(image), CVPixelBufferGetHeight(image));
    // SAFETY: Locked for reading while the rows are copied, and unlocked after. Each plane has
    // the rows and bytes per row that CoreVideo names.
    unsafe {
        assert_eq!(
            CVPixelBufferLockBaseAddress(image, CVPixelBufferLockFlags::ReadOnly),
            0
        );
        let plane = |index: usize, rows: usize| {
            let base = CVPixelBufferGetBaseAddressOfPlane(image, index).cast::<u8>();
            let stride = CVPixelBufferGetBytesPerRowOfPlane(image, index);
            (0..rows)
                .flat_map(|y| std::slice::from_raw_parts(base.add(y * stride), width))
                .copied()
                .collect::<Vec<u8>>()
        };
        let picture = Yuv {
            width,
            height,
            luma: plane(0, height),
            chroma: plane(1, height / 2),
        };
        CVPixelBufferUnlockBaseAddress(image, CVPixelBufferLockFlags::ReadOnly);
        picture
    }
}
