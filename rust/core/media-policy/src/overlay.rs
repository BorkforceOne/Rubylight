//! The couch menu's panel as the converters draw it into the stream
//! (`docs/couch-menu-design.md` sections 6.2 and 6.3). While an overlay is
//! set, each conversion runs a second pass over the panel's blocks only, its
//! colours read from the panel image instead of the capture; closed, the
//! conversions record exactly what they did before.
use anyhow::{Result, ensure};
use std::sync::Arc;

/// Target-pixel alignment of the panel's origin and size.
pub const ALIGN: u32 = 16;

/// One published panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overlay {
    /// Rises whenever the panel changes; the converters upload it only then.
    pub revision: u64,
    /// Target pixels, multiples of [`ALIGN`].
    pub origin: [u32; 2],
    pub size: [u32; 2],
    /// Whole-number magnification of `rgba`.
    pub scale: u32,
    /// The panel at 1x, `size / scale` pixels, RGBA8 sRGB.
    pub rgba: Arc<[u8]>,
}

impl Overlay {
    pub fn new(
        revision: u64,
        origin: [u32; 2],
        size: [u32; 2],
        scale: u32,
        rgba: Arc<[u8]>,
    ) -> Self {
        Self {
            revision,
            origin,
            size,
            scale,
            rgba,
        }
    }
    /// The panel image's size, `size / scale`.
    pub fn image_size(&self) -> [u32; 2] {
        self.size.map(|v| v / self.scale.max(1))
    }
    /// Refuse a panel the passes cannot draw on a `target`-sized stream:
    /// every format's blocks must lie wholly inside or outside it.
    pub fn validate(&self, target: [u32; 2]) -> Result<()> {
        ensure!(self.scale >= 1, "couch menu overlay: scale 0");
        ensure!(
            self.size
                .iter()
                .all(|&v| v > 0 && v.is_multiple_of(self.scale)),
            "couch menu overlay: size {:?} is not a nonzero multiple of scale {}",
            self.size,
            self.scale
        );
        ensure!(
            self.origin
                .iter()
                .chain(&self.size)
                .all(|v| v.is_multiple_of(ALIGN)),
            "couch menu overlay: origin {:?} or size {:?} not aligned to {ALIGN}",
            self.origin,
            self.size
        );
        ensure!(
            (0..2).all(
                |i| u64::from(self.origin[i]) + u64::from(self.size[i]) <= u64::from(target[i])
            ),
            "couch menu overlay: {:?} at {:?} does not fit the {target:?} stream",
            self.size,
            self.origin
        );
        let [width, height] = self.image_size();
        ensure!(
            self.rgba.len() as u64 == u64::from(width) * u64::from(height) * 4,
            "couch menu overlay: {} bytes for a {width}x{height} image",
            self.rgba.len()
        );
        Ok(())
    }
    /// `cbuffer Menu` (b2, beside `Config` at b0) in `shaders/color.hlsl`:
    /// origin, size, the first block and the block count for `block`-sized
    /// threads (2x2, or 2x1 for packing version 1), and the scale.
    pub fn constants(&self, block: [u32; 2]) -> [u32; 12] {
        [
            self.origin[0],
            self.origin[1],
            self.size[0],
            self.size[1],
            self.origin[0] / block[0],
            self.origin[1] / block[1],
            self.size[0] / block[0],
            self.size[1] / block[1],
            self.scale,
            0,
            0,
            0,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlay(origin: [u32; 2], size: [u32; 2], scale: u32) -> Overlay {
        let pixels = (size[0] / scale.max(1)) * (size[1] / scale.max(1));
        Overlay {
            revision: 1,
            origin,
            size,
            scale,
            rgba: vec![255; pixels as usize * 4].into(),
        }
    }

    #[test]
    fn overlay_validation_rejects_unaligned_or_outside_panels() {
        let target = [1280, 720];
        overlay([16, 32], [576, 272], 1).validate(target).unwrap();
        overlay([0, 0], [1280, 720], 2).validate(target).unwrap();
        overlay([640, 448], [640, 272], 1).validate(target).unwrap();
        for (origin, size, scale) in [
            ([8, 32], [576, 272], 1),
            ([16, 40], [576, 272], 1),
            ([16, 32], [584, 272], 1),
            ([16, 32], [576, 280], 1),
            ([720, 32], [576, 272], 1),
            ([16, 464], [576, 272], 1),
            ([16, 32], [576, 272], 0),
            ([16, 32], [576, 272], 3),
            ([16, 32], [0, 272], 1),
        ] {
            assert!(
                overlay(origin, size, scale).validate(target).is_err(),
                "{origin:?} {size:?} x{scale}"
            );
        }
        let mut short = overlay([16, 32], [576, 272], 2);
        short.rgba = vec![255; 288 * 136 * 4 - 4].into();
        assert!(short.validate(target).is_err());
        let huge = Overlay {
            origin: [u32::MAX - 15, 0],
            ..overlay([0, 0], [16, 16], 1)
        };
        assert!(huge.validate(target).is_err());
    }

    #[test]
    fn overlay_constants_count_blocks_of_the_pass() {
        let panel = overlay([32, 48], [576, 272], 2);
        assert_eq!(
            panel.constants([2, 2]),
            [32, 48, 576, 272, 16, 24, 288, 136, 2, 0, 0, 0]
        );
        assert_eq!(
            panel.constants([2, 1]),
            [32, 48, 576, 272, 16, 48, 288, 272, 2, 0, 0, 0]
        );
    }
}
