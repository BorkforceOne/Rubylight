//! Native 4:2:0 output on the display driver's compute queue, added 2026-12-28.
//!
//! Extends Rubylight's control plane based on punktfunk's `pf-driver-proto`
//! by Enrico Bühler (unom), MIT OR Apache-2.0 (<https://github.com/unom/punktfunk>).

use super::{Reader, SetFenceRingRequest, WireError, Writer};
use crate::{modes, ring};

/// Validated `Config` from color.hlsl. The driver selects one of two built-in
/// shaders. No second input resource, positioning, scaling or packed chroma.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirectRgb([u32; 20]);

impl DirectRgb {
    pub fn new(values: [u32; 20]) -> Result<Self, WireError> {
        let [
            width,
            height,
            output_width,
            output_height,
            pixel,
            hdr,
            matrix,
            full,
            ten,
            ..,
        ] = values;
        if (width, height) != (output_width, output_height)
            || [width, height]
                .iter()
                .any(|&v| !(2..=modes::MAX_DIMENSION).contains(&v) || v % 2 != 0)
        {
            return Err(WireError::Invalid("native 4:2:0 dimensions"));
        }
        if !matches!((pixel, hdr, ten, matrix), (0, 0, 0, 0..=2) | (1, 1, 1, 2))
            || full > 1
            || values[11..=16] != [0; 6] // packing and pointer
            || values[17] > 1 // tone mapping has no effect on these two variants
            || values[18] != 0
        // no SDR FP16 desktop
        {
            return Err(WireError::Invalid("direct color format"));
        }
        // Check the float words as well as integer flags at the driver boundary.
        // 10,000 nits in 80-nit scRGB units, and log2(10,000) rounded up.
        if values[9..=10]
            .iter()
            .any(|&bits| !(f32::MIN_POSITIVE..=125.0).contains(&f32::from_bits(bits)))
            || !(0.0..=14.0).contains(&f32::from_bits(values[19]))
        {
            return Err(WireError::Invalid("direct luminance"));
        }
        Ok(Self(values))
    }

    pub fn values(&self) -> &[u32; 20] {
        &self.0
    }

    pub fn width(&self) -> u32 {
        self.0[0]
    }

    pub fn height(&self) -> u32 {
        self.0[1]
    }

    pub fn ten_bit(&self) -> bool {
        self.0[8] != 0
    }

    pub fn source_format(&self) -> u32 {
        if self.ten_bit() {
            ring::FORMAT_RGBA16F
        } else {
            ring::FORMAT_BGRA8
        }
    }

    /// DXGI_FORMAT of the shared textures, fixed for the generation.
    pub fn target_format(&self) -> u32 {
        if self.ten_bit() {
            104 // DXGI_FORMAT_P010
        } else {
            103 // DXGI_FORMAT_NV12
        }
    }
}

/// [`super::IOCTL_SET_DIRECT_RING`] input. The original ring and header
/// describe the RGB source. All texture handles carry the converted format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetDirectRingRequest {
    pub fenced: SetFenceRingRequest,
    pub conversion: DirectRgb,
}

impl SetDirectRingRequest {
    pub const SIZE: usize = SetFenceRingRequest::SIZE + 20 * 4;

    #[must_use]
    pub fn encode(&self) -> [u8; Self::SIZE] {
        let mut writer = Writer::new().bytes(&self.fenced.encode());
        for &value in self.conversion.values() {
            writer = writer.u32(value);
        }
        writer.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        let mut reader = Reader::new(bytes, Self::SIZE)?;
        let fenced = SetFenceRingRequest::decode(&reader.take::<{ SetFenceRingRequest::SIZE }>())?;
        let conversion = DirectRgb::new(core::array::from_fn(|_| reader.u32()))?;
        let request = Self { fenced, conversion };
        request.check_source()?;
        Ok(request)
    }

    fn check_source(&self) -> Result<(), WireError> {
        let source = &self.fenced.ring;
        let color = self.conversion;
        if (source.width, source.height, source.format)
            != (color.width(), color.height(), color.source_format())
        {
            return Err(WireError::Invalid("direct source"));
        }
        Ok(())
    }

    pub fn validate(&self) -> Result<(), WireError> {
        self.fenced.validate()?;
        self.check_source()
    }

    pub fn handles(&self) -> impl Iterator<Item = u64> + '_ {
        self.fenced.handles()
    }
}
