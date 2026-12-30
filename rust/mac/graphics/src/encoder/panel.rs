//! The couch menu's panel, drawn into the converted picture.
//!
//! The panel is opaque and in the stream's own pixels, so it goes over the converted picture and
//! costs a copy of its rows. It is converted only when it changes.

use super::plan::Matrix;
use crate::overlay::Overlay;

#[derive(Clone, Copy)]
pub(super) struct Format {
    pub matrix: Matrix,
    pub full_range: bool,
    pub ten_bit: bool,
    pub yuv444: bool,
}

/// Luma and interleaved chroma in the session's immutable format.
#[derive(Default)]
pub(super) struct Panel {
    made_for: Option<Overlay>,
    luma: Vec<u8>,
    chroma: Vec<u8>,
}

/// One plane of a locked picture.
pub(super) struct Plane<'a> {
    pub bytes: &'a mut [u8],
    pub stride: usize,
}

struct Weights {
    luma: [f32; 3],
    blue: f32,
    red: f32,
    base: f32,
    luma_scale: f32,
    chroma_scale: f32,
}

impl Weights {
    fn new(matrix: Matrix, full_range: bool) -> Self {
        let (red, blue) = match matrix {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Pq => (0.2627, 0.0593),
            Matrix::Bt709 => (0.2126, 0.0722),
        };
        let (base, luma_scale, chroma_scale) = if full_range {
            (0., 1., 1.)
        } else {
            (16., 219. / 255., 224. / 255.)
        };
        Self {
            luma: [red, 1. - red - blue, blue],
            blue: 0.5 / (1. - blue),
            red: 0.5 / (1. - red),
            base,
            luma_scale,
            chroma_scale,
        }
    }
    fn luma(&self, rgb: [f32; 3]) -> f32 {
        rgb.iter()
            .zip(self.luma)
            .map(|(value, by)| value * by)
            .sum()
    }
}

impl Panel {
    fn prepare(&mut self, overlay: &Overlay, format: Format) {
        if self.made_for.as_ref() == Some(overlay) {
            return;
        }
        let Format {
            matrix,
            full_range,
            ten_bit,
            yuv444,
        } = format;
        let weights = Weights::new(matrix, full_range);
        let [width, height] = overlay.size.map(|side| side as usize);
        let scale = overlay.scale as usize;
        let across = width / scale;
        let pixel = |x: usize, y: usize| -> [f32; 3] {
            let at = (y / scale * across + x / scale) * 4;
            let [r, g, b] = [0, 1, 2].map(|c| overlay.rgba[at + c]);
            if matrix == Matrix::Pq {
                butterpollo_media_policy::hdr::color::blend_pq10([0; 3], [r, g, b, 255], 203.)
                    .map(|code| code as f32 * 255. / 1023.)
            } else {
                [r, g, b].map(f32::from)
            }
        };
        let write = |bytes: &mut Vec<u8>, value: f32| {
            if ten_bit {
                let scale = if full_range { 1023. / 255. } else { 4. };
                let code = (value * scale).round().clamp(0., 1023.) as u16;
                bytes.extend_from_slice(&(code << 6).to_le_bytes());
            } else {
                bytes.push(value.round().clamp(0., 255.) as u8);
            }
        };
        self.luma.clear();
        self.chroma.clear();
        for y in 0..height {
            for x in 0..width {
                let luma = weights.luma(pixel(x, y));
                write(&mut self.luma, weights.base + luma * weights.luma_scale);
            }
        }
        let step = if yuv444 { 1 } else { 2 };
        for y in (0..height).step_by(step) {
            for x in (0..width).step_by(step) {
                let mean = if yuv444 {
                    pixel(x, y)
                } else {
                    let four = [
                        pixel(x, y),
                        pixel(x + 1, y),
                        pixel(x, y + 1),
                        pixel(x + 1, y + 1),
                    ];
                    [0, 1, 2].map(|channel| four.iter().map(|p| p[channel]).sum::<f32>() / 4.)
                };
                let luma = weights.luma(mean);
                for difference in [
                    (mean[2] - luma) * weights.blue,
                    (mean[0] - luma) * weights.red,
                ] {
                    write(&mut self.chroma, 128. + difference * weights.chroma_scale);
                }
            }
        }
        self.made_for = Some(overlay.clone());
    }

    /// Draws an overlay that was validated against the picture's size.
    pub fn draw(&mut self, overlay: &Overlay, format: Format, luma: Plane<'_>, chroma: Plane<'_>) {
        self.prepare(overlay, format);
        let [left, top] = overlay.origin.map(|at| at as usize);
        let width = overlay.size[0] as usize;
        let word = if format.ten_bit { 2 } else { 1 };
        let step = if format.yuv444 { 1 } else { 2 };
        for (plane, rows, top, bytes) in [
            (luma, &self.luma, top, word),
            (chroma, &self.chroma, top / step, word * 2 / step),
        ] {
            let width = width * bytes;
            let left = left * bytes;
            for (y, row) in rows.chunks_exact(width).enumerate() {
                let at = (top + y) * plane.stride + left;
                plane.bytes[at..at + width].copy_from_slice(row);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(colour: [u8; 3], matrix: Matrix, full_range: bool) -> (u8, u8, u8) {
        let rgba: Vec<u8> = (0..64)
            .flat_map(|_| [colour[0], colour[1], colour[2], 255])
            .collect();
        let overlay = Overlay::new(1, [16, 16], [16, 16], 2, rgba.into());
        overlay.validate([64, 48]).unwrap();
        let (mut luma, mut chroma) = (vec![1u8; 80 * 48], vec![1u8; 80 * 24]);
        Panel::default().draw(
            &overlay,
            Format {
                matrix,
                full_range,
                ten_bit: false,
                yuv444: false,
            },
            Plane {
                bytes: &mut luma,
                stride: 80,
            },
            Plane {
                bytes: &mut chroma,
                stride: 80,
            },
        );
        // Exactly its own square is touched.
        assert_eq!(
            luma.iter().filter(|&&value| value == 1).count(),
            80 * 48 - 256
        );
        assert_eq!(
            (luma[16 * 80 + 15], luma[15 * 80 + 16], luma[32 * 80 + 16]),
            (1, 1, 1)
        );
        assert_eq!(
            chroma.iter().filter(|&&value| value == 1).count(),
            80 * 24 - 128
        );
        (
            luma[31 * 80 + 31],
            chroma[8 * 80 + 16],
            chroma[15 * 80 + 31],
        )
    }

    #[test]
    fn the_panel_takes_the_streams_matrix_and_range() {
        // The published values of the 100 % colour bars.
        assert_eq!(
            drawn([255, 255, 255], Matrix::Bt709, false),
            (235, 128, 128)
        );
        assert_eq!(drawn([255, 0, 0], Matrix::Bt709, false), (63, 102, 240));
        assert_eq!(drawn([255, 0, 0], Matrix::Bt601, false), (81, 90, 240));
        assert_eq!(drawn([0, 0, 255], Matrix::Bt709, false), (32, 240, 118));
        assert_eq!(drawn([0, 0, 0], Matrix::Bt709, true), (0, 128, 128));
        assert_eq!(drawn([255, 255, 255], Matrix::Bt709, true), (255, 128, 128));
    }
}
