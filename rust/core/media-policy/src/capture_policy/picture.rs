//! Pixel meaning, host-memory pictures and pointer shapes shared by capture and encoding.
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pixel {
    Bgra8,
    RgbaF16,
    Rgba10Pq,
    /// FP16 as [`Self::RgbaF16`], but the game drew HDR10 (PQ, BT.2020) without telling Windows,
    /// which took the codes for sRGB: linear 1.0 at Windows' SDR brightness is code 1.0. Never a
    /// capture's own format: the stream labels a picture so when the player chose it
    /// (`GpuImage::read_as_hdr10`).
    RgbaF16Pq,
}

impl Pixel {
    /// Four half floats a pixel.
    pub fn is_fp16(self) -> bool {
        matches!(self, Self::RgbaF16 | Self::RgbaF16Pq)
    }
}

/// A captured picture in host memory. The stride includes any row padding.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub bytes: Vec<u8>,
    pub captured: Instant,
    pub pixel: Pixel,
}

/// A shown pointer supplied beside a picture.
pub struct PointerShape<'a> {
    pub width: u32,
    pub height: u32,
    /// Top-left position of the pointer on the captured desktop, in pixels.
    pub position: [i32; 2],
    /// The point that clicks, from the shape's top left.
    pub hotspot: [i32; 2],
    /// Logic alpha (0 transparent, 128 inverts the screen by the pixel's color, 255
    /// opaque) for monochrome and masked shapes; straight alpha otherwise.
    pub logic: bool,
    /// HDR cursor white level in nits when supplied by the virtual display driver (`QueryHardwareCursor3`).
    pub sdr_white_nits: Option<f32>,
    /// `width * height` RGBA pixels, rows top to bottom; a shape seen again shares them.
    pub pixels: &'a std::sync::Arc<[u8]>,
}

/// Quantizes an optional per-cursor HDR white level in nits to the packed integer
/// representation used by `color.hlsl` (`80..=1000`, or `0` when absent, non-positive,
/// or non-finite so the shader falls back to whole-frame `sdrWhiteScale`).
pub fn quantize_sdr_white_nits(sdr_white_nits: Option<f32>) -> u16 {
    sdr_white_nits
        .filter(|n| n.is_finite() && *n > 0.0)
        .map_or(0u16, |n| n.round().clamp(80.0, 1000.0) as u16)
}

impl PointerShape<'_> {
    /// Centre focus on the point that clicks, clamped to the visible picture.
    pub fn focus(&self, source: (u32, u32), target: (u32, u32)) -> (i32, i32) {
        scale_cursor_hotspot(
            self.position,
            self.hotspot,
            (self.width, self.height),
            source,
            target,
        )
    }
}

/// Maps a cursor hotspot from `source` capture coordinates into `target` encoded picture
/// pixels, matching the aspect-preserving letterbox placement used by `color.hlsl`
/// (`crate::display_policy::letterbox`). The hotspot offset is clamped
/// inside `size` and the resulting source pixel is clamped inside `source`.
pub fn scale_cursor_hotspot(
    position: [i32; 2],
    hotspot: [i32; 2],
    size: (u32, u32),
    source: (u32, u32),
    target: (u32, u32),
) -> (i32, i32) {
    if source.0 == 0 || source.1 == 0 || target.0 == 0 || target.1 == 0 {
        return (0, 0);
    }
    let (ox, oy, pw, ph) = crate::display_policy::letterbox(source, target);
    let scale = |pos: i32, hot: i32, extent: u32, src: u32, offset: u32, active: u32| -> i32 {
        if active == 0 {
            return offset as i32;
        }
        let hot_offset = if extent > 0 {
            hot.clamp(0, extent.saturating_sub(1) as i32)
        } else {
            0
        };
        let src_coord = (i64::from(pos) + i64::from(hot_offset)).clamp(0, i64::from(src) - 1);
        let scaled = ((src_coord * i64::from(active) + i64::from(src) / 2) / i64::from(src))
            .min(i64::from(active - 1));
        (i64::from(offset) + scaled) as i32
    };
    (
        scale(position[0], hotspot[0], size.0, source.0, ox, pw),
        scale(position[1], hotspot[1], size.1, source.1, oy, ph),
    )
}

#[cfg(test)]
mod tests {
    use super::scale_cursor_hotspot;

    #[test]
    fn focus_cursor_scales_clamped_hotspot_into_target_pixels() {
        // Top-left arrow (hotspot 0,0) on a 3840x2160 desktop scaled to 1920x1080.
        assert_eq!(
            scale_cursor_hotspot([1000, 500], [0, 0], (64, 64), (3840, 2160), (1920, 1080)),
            (500, 250)
        );
        // Centered crosshair cursor (hotspot 16,16) at 1:1.
        assert_eq!(
            scale_cursor_hotspot([400, 300], [16, 16], (32, 32), (1920, 1080), (1920, 1080)),
            (416, 316)
        );
        // Out-of-bounds hotspot clamps inside the bitmap.
        assert_eq!(
            scale_cursor_hotspot([100, 200], [99, -5], (32, 32), (1920, 1080), (1920, 1080)),
            (131, 200)
        );
        // Zero-sized source or target returns (0, 0) safely.
        assert_eq!(
            scale_cursor_hotspot([100, 200], [4, 4], (32, 32), (0, 1080), (1920, 1080)),
            (0, 0)
        );
        assert_eq!(
            scale_cursor_hotspot([100, 200], [4, 4], (32, 32), (1920, 1080), (1920, 0)),
            (0, 0)
        );
    }

    #[test]
    fn scale_cursor_hotspot_respects_letterboxing_and_pillarboxing() {
        // 21:9 (2560x1080) -> 16:9 (1920x1080): letterbox places active rect at (0, 134, 1920, 810).
        assert_eq!(
            scale_cursor_hotspot([0, 0], [0, 0], (32, 32), (2560, 1080), (1920, 1080)),
            (0, 134)
        );
        assert_eq!(
            scale_cursor_hotspot([1280, 540], [0, 0], (32, 32), (2560, 1080), (1920, 1080)),
            (960, 539)
        );
        assert_eq!(
            scale_cursor_hotspot([2559, 1079], [0, 0], (32, 32), (2560, 1080), (1920, 1080)),
            (1919, 943)
        );
        // Off-screen cursor coordinates clamp inside the active picture, never into black bars.
        assert_eq!(
            scale_cursor_hotspot([-20, -20], [0, 0], (32, 32), (2560, 1080), (1920, 1080)),
            (0, 134)
        );
        assert_eq!(
            scale_cursor_hotspot([2600, 1200], [31, 31], (32, 32), (2560, 1080), (1920, 1080)),
            (1919, 943)
        );

        // 4:3 (1440x1080) -> 16:9 (1920x1080): pillarbox places active rect at (240, 0, 1440, 1080).
        assert_eq!(
            scale_cursor_hotspot([0, 0], [0, 0], (32, 32), (1440, 1080), (1920, 1080)),
            (240, 0)
        );
        assert_eq!(
            scale_cursor_hotspot([720, 540], [0, 0], (32, 32), (1440, 1080), (1920, 1080)),
            (960, 540)
        );
        assert_eq!(
            scale_cursor_hotspot([1439, 1079], [0, 0], (32, 32), (1440, 1080), (1920, 1080)),
            (1679, 1079)
        );
    }
}
