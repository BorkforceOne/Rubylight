//! Frame Warp passes, shader constants and HUD buffer layout shared by both capture backends.
use crate::capture_policy::picture::Pixel;
use anyhow::Result;

/// The largest thumbnail: `butterpollo_media_policy::frame_warp::THUMBNAIL_WIDTH`
/// by the tallest `thumbnail_height`.
pub const THUMBNAIL_EDGE: u32 = 256;
pub const THUMBNAIL_BYTES: u64 = THUMBNAIL_EDGE as u64 * THUMBNAIL_EDGE as u64;
/// HUD cells across or down at most
/// (`rubylight_protocol::frame_warp::MAX_MASK_EDGE`).
pub const MAX_GRID_EDGE: u32 = 2048;
/// The score from which a cell is HUD: it stayed through about 24
/// comparisons while the camera turned, and every change halves it.
pub const HUD_SCORE: u32 = 24;
/// `cbuffer FrameWarp` (b4).
pub const CONSTANTS: u32 = 16;

/// What to run over one capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pass {
    /// The thumbnail's width, a multiple of 4, and height, each at most
    /// [`THUMBNAIL_EDGE`].
    pub thumbnail: (u32, u32),
    /// The HUD work while the camera turns; `None` while it stands still.
    pub hud: Option<Hud>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hud {
    /// The mask cells across and down ([`hud_grid`]).
    pub grid: (u32, u32),
    /// Copy the mask bits back for `FrameWarpGpu::poll`; ignored while one
    /// copy is still being read.
    pub read: bool,
    /// How far apart, in the `at` of `FrameWarpGpu::submit`, the captures
    /// the pass compares are at least: the captures in between run none, so
    /// that a slow turn at a high frame rate still moves the scene far enough
    /// between the two for its pixels to change. 0 compares each capture with
    /// the one before.
    pub every_us: u64,
}
impl Pass {
    pub fn check(&self) -> Result<()> {
        let (width, height) = self.thumbnail;
        anyhow::ensure!(
            width % 4 == 0
                && (4..=THUMBNAIL_EDGE).contains(&width)
                && (1..=THUMBNAIL_EDGE).contains(&height),
            "Frame Warp thumbnail of {width}x{height}"
        );
        if let Some(hud) = &self.hud {
            anyhow::ensure!(
                (1..=MAX_GRID_EDGE).contains(&hud.grid.0)
                    && (1..=MAX_GRID_EDGE).contains(&hud.grid.1),
                "Frame Warp HUD grid of {}x{}",
                hud.grid.0,
                hud.grid.1
            );
        }
        Ok(())
    }
}

/// The HUD cells of a mask `width` cells wide over a `source` picture: as many
/// rows as keep the cells' shape the picture's, and no more cells than pixels.
/// `None` for no mask.
pub fn hud_grid(width: u16, source: (u32, u32)) -> Option<(u32, u32)> {
    if width == 0 || source.0 == 0 || source.1 == 0 {
        return None;
    }
    let across = u32::from(width).min(source.0).min(MAX_GRID_EDGE);
    let down =
        (u64::from(across) * u64::from(source.1) + u64::from(source.0) / 2) / u64::from(source.0);
    Some((across, (down as u32).clamp(1, source.1.min(MAX_GRID_EDGE))))
}

/// Where the HUD pass keeps its words in its buffer: a code per pixel, then
/// per cell its changed, textured and textured-and-changed pixels, then per
/// cell the score, then the mask bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub codes: u32,
    pub counts: u32,
    pub scores: u32,
    pub bits: u32,
    /// Mask words per row.
    pub stride: u32,
    pub words: u64,
}
pub fn layout(source: (u32, u32), grid: (u32, u32)) -> Result<Layout> {
    let pixels = u64::from(source.0) * u64::from(source.1);
    let cells = u64::from(grid.0) * u64::from(grid.1);
    let stride = grid.0.div_ceil(32);
    // Oversize inputs must reach the same refusal even if the intermediate
    // word count exceeds u64 before a caller has validated its pass.
    let bits = pixels.saturating_add(cells.saturating_mul(4));
    let words = bits.saturating_add(u64::from(stride) * u64::from(grid.1));
    anyhow::ensure!(
        words <= u64::from(u32::MAX),
        "Frame Warp HUD buffer for {}x{}",
        source.0,
        source.1
    );
    Ok(Layout {
        codes: 0,
        counts: pixels as u32,
        scores: (pixels + 3 * cells) as u32,
        bits: bits as u32,
        stride,
        words,
    })
}
/// `cbuffer FrameWarp`'s values.
pub fn constants(
    source: (u32, u32),
    pixel: Pixel,
    pass: &Pass,
    mode: u32,
    layout: Option<&Layout>,
) -> [u32; CONSTANTS as usize] {
    let grid = pass.hud.map_or((0, 0), |hud| hud.grid);
    let pixel = match pixel {
        Pixel::Bgra8 => 0,
        // HDR10 codes Windows composed as sRGB still grow with the light, all this pass needs.
        Pixel::RgbaF16 | Pixel::RgbaF16Pq => 1,
        Pixel::Rgba10Pq => 2,
    };
    let layout = layout.copied().unwrap_or(Layout {
        codes: 0,
        counts: 0,
        scores: 0,
        bits: 0,
        stride: 0,
        words: 0,
    });
    [
        source.0,
        source.1,
        pass.thumbnail.0,
        pass.thumbnail.1,
        grid.0,
        grid.1,
        pixel,
        mode,
        0,
        layout.codes,
        layout.counts,
        layout.scores,
        layout.bits,
        layout.stride,
        HUD_SCORE,
        0,
    ]
}
/// `fwMode` of the score pass: clear the counts only, score, or start over.
pub const CLEAR: u32 = 0;
pub const SCORE: u32 = 1;
pub const RESET: u32 = 2;

/// A finished thumbnail: `width` x `height` luma bytes, rows top to bottom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThumbnailReadout {
    /// What `FrameWarpGpu::submit` was given for the capture.
    pub at: u64,
    pub width: usize,
    pub height: usize,
    pub luma: Vec<u8>,
}
/// A finished HUD mask: `height` rows of `width.div_ceil(32)` words, bit `i`
/// of word `w` being column `32 * w + i`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaskReadout {
    pub width: u32,
    pub height: u32,
    pub words: Vec<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_grid_keeps_the_picture_shape_and_no_more_cells_than_pixels() {
        assert_eq!(hud_grid(0, (1920, 1080)), None);
        assert_eq!(hud_grid(64, (0, 1080)), None);
        assert_eq!(hud_grid(480, (1920, 1080)), Some((480, 270)));
        assert_eq!(hud_grid(960, (1920, 1080)), Some((960, 540)));
        // A 21:9 picture rounds to the nearest row.
        assert_eq!(hud_grid(512, (3440, 1440)), Some((512, 214)));
        // A capture smaller than the mask: a cell per pixel at most.
        assert_eq!(hud_grid(1024, (640, 360)), Some((640, 360)));
        assert_eq!(hud_grid(4096, (7680, 4320)), Some((2048, 1152)));
        // A very wide picture keeps at least one row.
        assert_eq!(hud_grid(8, (4000, 10)), Some((8, 1)));
    }

    #[test]
    fn the_hud_words_follow_one_another() {
        let layout = layout((100, 50), (40, 20)).unwrap();
        assert_eq!(
            layout,
            Layout {
                codes: 0,
                counts: 5000,
                scores: 7400,
                bits: 8200,
                stride: 2,
                words: 8240,
            }
        );
        assert!(super::layout((65536, 65536), (2048, 2048)).is_err());
        assert!(super::layout((1, 1), (u32::MAX, u32::MAX)).is_err());
    }

    #[test]
    fn constants_match_the_shader_cbuffer() {
        let pass = Pass {
            thumbnail: (256, 144),
            hud: Some(Hud {
                grid: (40, 20),
                read: true,
                every_us: 0,
            }),
        };
        let layout = layout((100, 50), (40, 20)).unwrap();
        assert_eq!(
            constants((100, 50), Pixel::Rgba10Pq, &pass, SCORE, Some(&layout)),
            [
                100, 50, 256, 144, 40, 20, 2, 1, 0, 0, 5000, 7400, 8200, 2, HUD_SCORE, 0
            ]
        );
        let thumbnail_only = Pass {
            thumbnail: (256, 144),
            hud: None,
        };
        assert_eq!(
            constants((1920, 1080), Pixel::RgbaF16, &thumbnail_only, CLEAR, None),
            [
                1920, 1080, 256, 144, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, HUD_SCORE, 0
            ]
        );
    }

    #[test]
    fn passes_outside_the_buffers_are_refused() {
        let pass = |thumbnail, hud| Pass { thumbnail, hud };
        assert!(pass((256, 144), None).check().is_ok());
        assert!(pass((256, 256), None).check().is_ok());
        assert!(pass((258, 144), None).check().is_err());
        assert!(pass((254, 144), None).check().is_err());
        assert!(pass((256, 257), None).check().is_err());
        assert!(pass((256, 0), None).check().is_err());
        let hud = |grid| {
            Some(Hud {
                grid,
                read: false,
                every_us: 0,
            })
        };
        assert!(pass((256, 144), hud((2048, 1152))).check().is_ok());
        assert!(pass((256, 144), hud((2049, 1152))).check().is_err());
        assert!(pass((256, 144), hud((64, 0))).check().is_err());
    }
}
