//! Captured pictures on macOS.

use super::{Device, Yuv420, stream::FormatError};
use anyhow::{Context, Result, ensure};
use objc2_core_foundation::CFRetained;
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
    kCVPixelFormatType_32BGRA, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use std::{sync::Arc, time::Instant};

pub use butterpollo_media_policy::capture_policy::picture::{Image, Pixel, PointerShape};

enum FrameOwner {
    Host { bytes: Vec<u8>, stride: usize },
    Surface(CFRetained<CVPixelBuffer>),
}

// SAFETY: A retained ScreenCaptureKit buffer keeps its surface out of the pool. We only
// share completed frames for reading, and CoreVideo permits release on any thread.
unsafe impl Send for FrameOwner {}
// SAFETY: The bytes are immutable for this lifetime. CPU readers also take a read lock.
unsafe impl Sync for FrameOwner {}

struct ReadLock<'a>(&'a CVPixelBuffer);

impl Drop for ReadLock<'_> {
    fn drop(&mut self) {
        // SAFETY: Created only after a successful read lock on this retained buffer.
        unsafe { CVPixelBufferUnlockBaseAddress(self.0, CVPixelBufferLockFlags::ReadOnly) };
    }
}

/// One captured picture, shared with every stream that shows it.
#[derive(Clone)]
pub struct GpuImage {
    pub width: u32,
    pub height: u32,
    pub pixel: Pixel,
    /// When the display showed it.
    pub captured: Instant,
    /// When this process learned of it.
    pub detected: Instant,
    /// The source's own stamp, for diagnostics.
    pub wgc_stamp: Option<Instant>,
    pub acquired: Instant,
    pub drawn: Option<butterpollo_media_policy::drawing_wait::Drawn>,
    pub copied_from: Option<u64>,
    /// When the capture gave it to the stream.
    pub published: Instant,
    pub gpu: Device,
    frame: Arc<FrameOwner>,
    pub focus: Option<bool>,
    /// The publication that first showed this content; 0 when unset.
    pub origin: u64,
    /// False when only the pointer changed.
    pub desktop_updated: bool,
}

impl GpuImage {
    pub(crate) fn from_pixel_buffer(
        gpu: Device,
        buffer: CFRetained<CVPixelBuffer>,
        captured: Instant,
        detected: Instant,
    ) -> Result<Self> {
        let format = CVPixelBufferGetPixelFormatType(&buffer);
        let hdr = gpu.display_in_hdr() == Some(true);
        ensure!(
            format
                == if hdr {
                    objc2_core_video::kCVPixelFormatType_444YpCbCr10BiPlanarFullRange
                } else if gpu.yuv.is_some() {
                    kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
                } else {
                    kCVPixelFormatType_32BGRA
                },
            FormatError("ScreenCaptureKit returned a picture in an unexpected format")
        );
        if gpu.yuv.is_some() {
            use objc2_core_video::*;
            // SAFETY: These CoreVideo keys and values are constants. Read only
            // the immutable attachments, with no propagation mode requested.
            unsafe {
                for (key, value) in [
                    (
                        kCVImageBufferColorPrimariesKey,
                        kCVImageBufferColorPrimaries_ITU_R_709_2,
                    ),
                    (
                        kCVImageBufferTransferFunctionKey,
                        kCVImageBufferTransferFunction_ITU_R_709_2,
                    ),
                    (
                        kCVImageBufferYCbCrMatrixKey,
                        kCVImageBufferYCbCrMatrix_ITU_R_709_2,
                    ),
                ] {
                    let actual = buffer.attachment(key, std::ptr::null_mut());
                    ensure!(
                        actual.as_deref() == Some(value),
                        FormatError("ScreenCaptureKit did not supply BT.709 colour")
                    );
                }
            }
        }
        let width = CVPixelBufferGetWidth(&buffer).try_into()?;
        let height = CVPixelBufferGetHeight(&buffer).try_into()?;
        ensure!(
            width > 0 && height > 0,
            "ScreenCaptureKit returned an empty picture"
        );
        Ok(Self {
            width,
            height,
            // The SDR tag describes readback. A native 420v surface must be
            // converted before exposing packed pixels to a CPU consumer.
            pixel: if hdr { Pixel::Rgba10Pq } else { Pixel::Bgra8 },
            captured,
            detected,
            wgc_stamp: Some(captured),
            acquired: Instant::now(),
            drawn: None,
            copied_from: None,
            published: detected,
            gpu,
            frame: Arc::new(FrameOwner::Surface(buffer)),
            focus: None,
            origin: 0,
            desktop_updated: true,
        })
    }

    pub(crate) fn pixel_buffer(&self) -> Option<&CVPixelBuffer> {
        match self.frame.as_ref() {
            FrameOwner::Surface(buffer) => Some(buffer),
            FrameOwner::Host { .. } => None,
        }
    }

    /// Borrow the captured picture only for this submission. VideoToolbox
    /// keeps its own reference until it finishes reading the immutable surface.
    pub(crate) fn native_surface(
        &self,
        wanted: Yuv420,
    ) -> Option<(CFRetained<CVPixelBuffer>, Arc<super::Loan>)> {
        if self.gpu.yuv != Some(wanted) || (self.width, self.height) != wanted.size {
            return None;
        }
        match self.frame.as_ref() {
            FrameOwner::Surface(buffer) => Some((buffer.clone(), self.gpu.surfaces.lend()?)),
            FrameOwner::Host { .. } => None,
        }
    }

    pub fn cursor_separated(&self) -> bool {
        false
    }

    pub fn pointer(&self) -> Option<PointerShape<'_>> {
        None
    }

    /// Takes `source`'s times and identity, for a picture made from it.
    pub fn inherit(&mut self, source: &GpuImage) {
        let (gpu, frame) = (self.gpu.clone(), self.frame.clone());
        let (width, height, pixel) = (self.width, self.height, self.pixel);
        *self = Self {
            gpu,
            frame,
            width,
            height,
            pixel,
            ..source.clone()
        };
    }

    pub fn in_hdr(&self) -> Option<bool> {
        if matches!(self.pixel, Pixel::RgbaF16Pq | Pixel::Rgba10Pq) {
            Some(true)
        } else {
            self.gpu.display_in_hdr()
        }
    }

    pub fn read_as_hdr10(&self) -> Option<Self> {
        (self.pixel == Pixel::RgbaF16).then(|| Self {
            pixel: Pixel::RgbaF16Pq,
            ..self.clone()
        })
    }

    pub fn clear_cursor_sdr_white(&mut self) {}

    pub fn leave_pointer_out(&mut self) {}

    pub fn clone_for_encode(&self, captured: Option<Instant>, _keep_pointer: bool) -> Self {
        let mut clone = self.clone();
        clone.captured = captured.unwrap_or(self.captured);
        clone
    }

    /// A tight CPU copy of this picture.
    pub fn readback(&self) -> Result<Image> {
        // The host can relabel picture metadata. Validate against the allocation
        // before sizing a CPU copy or taking the CoreVideo lock.
        if let Some(buffer) = self.pixel_buffer() {
            ensure!(
                self.pixel == Pixel::Bgra8
                    && [
                        kCVPixelFormatType_32BGRA,
                        kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
                    ]
                    .contains(&CVPixelBufferGetPixelFormatType(buffer))
                    && CVPixelBufferGetWidth(buffer) == self.width as usize
                    && CVPixelBufferGetHeight(buffer) == self.height as usize,
                "The picture does not match its captured surface"
            );
        }
        let bpp = if self.pixel.is_fp16() { 8 } else { 4 };
        let row_bytes = self.width as usize * bpp;
        let mut out = Vec::with_capacity(row_bytes * self.height as usize);
        match self.frame.as_ref() {
            FrameOwner::Host { bytes, stride } => {
                for row in bytes.chunks(*stride).take(self.height as usize) {
                    out.extend_from_slice(&row[..row_bytes]);
                }
            }
            FrameOwner::Surface(buffer) => {
                let converted;
                let buffer = if CVPixelBufferGetPixelFormatType(buffer)
                    == kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
                {
                    converted = crate::encoder::readable_bgra(buffer, self.width, self.height)?;
                    &*converted
                } else {
                    &**buffer
                };
                // SAFETY: The retained surface is read-only and the lock is paired by ReadLock.
                let status = unsafe {
                    CVPixelBufferLockBaseAddress(buffer, CVPixelBufferLockFlags::ReadOnly)
                };
                ensure!(status == 0, "Cannot read captured pixels ({status})");
                let _lock = ReadLock(buffer);
                let base = CVPixelBufferGetBaseAddress(buffer).cast::<u8>();
                let stride = CVPixelBufferGetBytesPerRow(buffer);
                ensure!(
                    !base.is_null() && stride >= row_bytes,
                    "Invalid captured surface"
                );
                for y in 0..self.height as usize {
                    // SAFETY: The locked BGRA buffer has at least this many rows and bytes
                    // per row. Never read uninitialized padding between scanlines.
                    out.extend_from_slice(unsafe {
                        std::slice::from_raw_parts(base.add(y * stride), row_bytes)
                    });
                }
            }
        }
        Ok(Image {
            width: self.width,
            height: self.height,
            stride: row_bytes,
            bytes: out,
            captured: self.captured,
            pixel: self.pixel,
        })
    }

    /// Wraps a host-memory [`Image`] as a [`GpuImage`].
    pub fn upload(gpu: &Device, image: &Image) -> Result<Self> {
        let bpp = if image.pixel.is_fp16() {
            8usize
        } else {
            4usize
        };
        let (width, height) = (image.width as usize, image.height as usize);
        let needed = image.stride.checked_mul(height);
        ensure!(
            width > 0
                && height > 0
                && width
                    .checked_mul(bpp)
                    .is_some_and(|row| image.stride >= row)
                && needed.is_some_and(|n| image.bytes.len() >= n),
            "invalid picture"
        );
        let now = Instant::now();
        Ok(Self {
            width: image.width,
            height: image.height,
            pixel: image.pixel,
            captured: image.captured,
            detected: image.captured,
            wgc_stamp: None,
            acquired: now,
            drawn: None,
            copied_from: None,
            published: now,
            gpu: gpu.clone(),
            frame: Arc::new(FrameOwner::Host {
                bytes: image.bytes.clone(),
                stride: image.stride,
            }),
            focus: None,
            origin: 0,
            desktop_updated: true,
        })
    }
}

pub fn capture_output_rgba(output: &str) -> Result<(u32, u32, Vec<u8>)> {
    ensure!(!output.is_empty(), "A desktop output is required");
    let mut capture = super::Capture::new(output, "screencapturekit")?;
    let image = capture
        .next_frame()?
        .context("No picture from the selected display")?;
    Ok((image.width, image.height, rgba(image)))
}

fn rgba(mut image: Image) -> Vec<u8> {
    for pixel in image.bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    image.bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_picture_skips_padding_and_makes_an_opaque_rgba_screenshot() -> Result<()> {
        let picture = GpuImage::upload(
            &Device::none(),
            &Image {
                width: 1,
                height: 2,
                pixel: Pixel::Bgra8,
                stride: 8,
                bytes: vec![1, 2, 3, 0, 0, 0, 0, 0, 4, 5, 6, 128, 0, 0, 0, 0],
                captured: Instant::now(),
            },
        )?;
        assert!(picture.pixel_buffer().is_none());
        assert_eq!(rgba(picture.readback()?), [3, 2, 1, 255, 6, 5, 4, 255]);
        Ok(())
    }
}
