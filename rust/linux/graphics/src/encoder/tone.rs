//! Between the curves of SDR and HDR, for pictures that are not what the stream carries: an SDR
//! desktop in an HDR stream and the other way round. Shared-memory capture and software encoders.
//! The HLG reference is color.hlsl, following Foundation Sunshine (AlkaidLab/foundation-sunshine
//! 880f1ef, Foundation Sunshine authors, GPL-3.0).
use crate::capture::Pixel;
use butterpollo_media_policy::rtsp::Negotiated;
use rayon::prelude::*;
use rubylight_linux_convert as convert;

/// Entries of the tables that go from light to a curve, spaced by the square root of the light.
const STEPS: usize = 4096;
const TO_2020: [[f32; 3]; 3] = [
    [0.627_404, 0.329_283, 0.043_313],
    [0.069_097, 0.919_540, 0.011_362],
    [0.016_391, 0.088_013, 0.895_595],
];
const TO_709: [[f32; 3]; 3] = [
    [1.660_491, -0.587_641, -0.072_850],
    [-0.124_550, 1.132_9, -0.008_349],
    [-0.018_151, -0.100_579, 1.118_73],
];

/// Nits for a PQ value, both from 0 to 1 (SMPTE ST 2084, 1 being 10,000 nits).
fn pq_light(value: f32) -> f32 {
    let power = value.max(0.).powf(1. / 78.84375);
    ((power - 0.835_937_5).max(0.) / (18.851_563 - 18.6875 * power)).powf(1. / 0.159_301_76)
}
fn pq_value(light: f32) -> f32 {
    let power = light.clamp(0., 1.).powf(0.159_301_76);
    ((0.835_937_5 + 18.851_563 * power) / (1. + 18.6875 * power)).powf(78.84375)
}
fn srgb_light(value: f32) -> f32 {
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}
fn srgb_value(light: f32) -> f32 {
    let light = light.clamp(0., 1.);
    if light <= 0.003_130_8 {
        light * 12.92
    } else {
        1.055 * light.powf(1. / 2.4) - 0.055
    }
}
/// Keeps light up to three quarters of white and folds what is brighter into the rest.
fn fold(light: f32) -> f32 {
    const KNEE: f32 = 0.75;
    if light <= KNEE {
        light
    } else {
        let over = (light - KNEE) / (1. - KNEE);
        KNEE + (1. - KNEE) * (1. - (-over).exp())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Transfer {
    Sdr,
    WideSdr,
    Pq,
    Hlg,
}
struct Tables {
    from: Pixel,
    white: f32,
    /// Light in units of the destination's reference level.
    light: Vec<f32>,
    value: Vec<u16>,
    /// Inverse HLG display gain by luminance. Empty on all other curves.
    gain: Vec<f32>,
    scale: f32,
}
pub(super) struct Tone {
    to: Transfer,
    bits: u32,
    compress: bool,
    tables: Option<Tables>,
}
impl Tone {
    pub fn new(stream: &Negotiated) -> Self {
        Self {
            to: if stream.hlg() {
                Transfer::Hlg
            } else if stream.hdr {
                Transfer::Pq
            } else if stream.color_matrix() == 2 {
                Transfer::WideSdr
            } else {
                Transfer::Sdr
            },
            bits: if stream.ten_bit() { 10 } else { 8 },
            compress: stream.sdr_tone_map,
            tables: None,
        }
    }
    pub fn needed(&self, pixel: Pixel) -> bool {
        self.to
            != if pixel == Pixel::Rgba10Pq {
                Transfer::Pq
            } else {
                Transfer::Sdr
            }
    }
    /// Converts straight from the supplied picture, or in place after composition.
    /// Fusing the copy with conversion avoids a serial pass over shared-memory 4K frames.
    pub fn run(
        &mut self,
        bytes: &mut [u8],
        stride: usize,
        fourcc: u32,
        from: Pixel,
        white: f32,
        source: Option<(&[u8], usize)>,
    ) -> u32 {
        let kept = self
            .tables
            .take()
            .filter(|tables| tables.from == from && tables.white == white);
        let tables = self.tables.insert(
            kept.unwrap_or_else(|| Tables::new(from, white, self.to, self.bits, self.compress)),
        );
        let matrix = if from != Pixel::Rgba10Pq {
            Some(&TO_2020)
        } else if self.to == Transfer::Sdr {
            Some(&TO_709)
        } else {
            None
        };
        let ten = matches!(
            fourcc,
            convert::XRGB2101010
                | convert::ARGB2101010
                | convert::XBGR2101010
                | convert::ABGR2101010
        );
        let (bits, mask) = if ten { (10, 0x3ff) } else { (8, 0xff) };
        let red_low = matches!(
            fourcc,
            convert::XBGR8888 | convert::ABGR8888 | convert::XBGR2101010 | convert::ABGR2101010
        );
        // The table has ten bits a value.
        let widen = |value: u32| if ten { value } else { value << 2 | value >> 6 };
        let out_bits = self.bits;
        bytes
            .par_chunks_mut(stride)
            .enumerate()
            .for_each(|(y, row)| {
                // Desktops repeat the same colour a lot.
                let mut last = (0u32, tables.pixel([0; 3], matrix, out_bits));
                let mut change = |pixel| {
                    let value = u32::from_le_bytes(pixel) & ((1 << (3 * bits)) - 1);
                    if value != last.0 {
                        let (low, high) = (value & mask, value >> (2 * bits) & mask);
                        let (red, blue) = if red_low { (low, high) } else { (high, low) };
                        let colour = [red, value >> bits & mask, blue].map(widen);
                        last = (value, tables.pixel(colour, matrix, out_bits));
                    }
                    last.1.to_le_bytes()
                };
                let pixels = row.as_chunks_mut::<4>().0;
                if let Some((input, pitch)) = source {
                    let from = input[y * pitch..].as_chunks::<4>().0;
                    for (to, &old) in pixels.iter_mut().zip(from) {
                        *to = change(old);
                    }
                } else {
                    for pixel in pixels {
                        *pixel = change(*pixel);
                    }
                }
            });
        if out_bits == 10 {
            convert::XRGB2101010
        } else {
            convert::XRGB8888
        }
    }
}
impl Tables {
    fn new(from: Pixel, white: f32, to: Transfer, bits: u32, compress: bool) -> Self {
        let peak = match to {
            Transfer::Sdr | Transfer::WideSdr => white,
            Transfer::Pq => 10_000.,
            Transfer::Hlg => 1000.,
        };
        let level = |index: usize| index as f32 / 1023.;
        let root = |index: usize| (index as f32 / (STEPS - 1) as f32).powi(2);
        let compress =
            compress && from == Pixel::Rgba10Pq && matches!(to, Transfer::Sdr | Transfer::WideSdr);
        let range = if compress { 10_000. / peak } else { 1. };
        let max_code = ((1u32 << bits) - 1) as f32;
        Self {
            from,
            white,
            light: (0..1024)
                .map(|index| {
                    if from == Pixel::Rgba10Pq {
                        pq_light(level(index)) * (10_000. / peak)
                    } else {
                        srgb_light(level(index)) * (white / peak)
                    }
                })
                .collect(),
            scale: (STEPS - 1) as f32 / range.sqrt(),
            value: (0..STEPS)
                .map(|index| {
                    let light = root(index) * range;
                    let light = if compress { fold(light) } else { light };
                    let encoded = match to {
                        Transfer::Sdr => srgb_value(light),
                        Transfer::Pq => pq_value(light),
                        Transfer::WideSdr if light < 0.018 => light * 4.5,
                        Transfer::WideSdr => 1.099 * light.powf(0.45) - 0.099,
                        Transfer::Hlg if light <= 1. / 12. => (3. * light).sqrt(),
                        Transfer::Hlg => {
                            0.178_832_77 * (12. * light - 0.284_668_92).ln() + 0.559_910_7
                        }
                    };
                    (encoded * max_code).round() as u16
                })
                .collect(),
            gain: if to == Transfer::Hlg {
                // Invert the 1000-nit BT.2100 reference display's system gamma, 1.2.
                (0..STEPS)
                    .map(|i| (10. * root(i)).max(1e-6).powf(-1. / 6.))
                    .collect()
            } else {
                Vec::new()
            },
        }
    }
    fn pixel(&self, colour: [u32; 3], matrix: Option<&[[f32; 3]; 3]>, bits: u32) -> u32 {
        let rgb = colour.map(|value| self.light[value as usize]);
        let mut light = matrix.map_or(rgb, |rows| {
            rows.map(|row| row[0] * rgb[0] + row[1] * rgb[1] + row[2] * rgb[2])
        });
        if !self.gain.is_empty() {
            let y = 0.2627 * light[0] + 0.678 * light[1] + 0.0593 * light[2];
            let index = (y * 0.1).clamp(0., 1.).sqrt() * (STEPS - 1) as f32;
            let gain = self.gain[(index + 0.5) as usize];
            light = light.map(|v| v * gain);
        }
        let value = light.map(|v| {
            let index = v.max(0.).sqrt() * self.scale;
            u32::from(self.value[((index + 0.5) as usize).min(STEPS - 1)])
        });
        value[0] << (2 * bits) | value[1] << bits | value[2]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn through(hdr: bool, from: Pixel, fourcc: u32, value: u32, white: f32) -> u32 {
        let stream = Negotiated {
            hdr,
            ..Negotiated::default()
        };
        let mut bytes = value.to_le_bytes().repeat(4);
        Tone::new(&stream).run(&mut bytes, 8, fourcc, from, white, None);
        u32::from_le_bytes(bytes[12..16].try_into().unwrap())
    }
    #[test]
    fn sdr_white_lands_on_its_nits() {
        let out = through(true, Pixel::Bgra8, convert::XRGB8888, 0x00ff_ffff, 203.);
        // 203 nits are 58 % of PQ.
        for channel in [out >> 20 & 0x3ff, out >> 10 & 0x3ff, out & 0x3ff] {
            assert!((592..=596).contains(&channel), "{channel}");
        }
    }
    #[test]
    fn hlg_reference_white_matches_for_sdr_and_pq_inputs() {
        let pq = through(true, Pixel::Bgra8, convert::XRGB8888, 0x00ff_ffff, 203.);
        for (pixel, fourcc, colour) in [
            (Pixel::Bgra8, convert::XRGB8888, 0x00ff_ffff),
            (Pixel::Rgba10Pq, convert::XRGB2101010, pq),
        ] {
            let mut tone = Tone::new(&Negotiated {
                hdr: true,
                hdr_format: rubylight_protocol::hdr::HLG,
                ..Negotiated::default()
            });
            let mut bytes = [0; 4];
            tone.run(
                &mut bytes,
                4,
                fourcc,
                pixel,
                203.,
                Some((&colour.to_le_bytes(), 4)),
            );
            // BT.2408: 203 nits are 75 percent of HLG.
            let reference = crate::color::hlg([203.0 / 80.0; 3]);
            let white = u32::from_le_bytes(bytes) & 1023;
            assert!(white.abs_diff(767) < 3);
            assert!(white.abs_diff((reference[0] * 1023.0).round() as u32) < 3);
        }
    }
    #[test]
    fn hdr_comes_back_as_sdr() {
        let hdr = through(true, Pixel::Bgra8, convert::XRGB8888, 0x0080_4020, 203.);
        let sdr = through(false, Pixel::Rgba10Pq, convert::XRGB2101010, hdr, 203.);
        for shift in [16, 8, 0] {
            let (was, is) = (0x0080_4020u32 >> shift & 0xff, sdr >> shift & 0xff);
            assert!(was.abs_diff(is) <= 3, "{was} {is}");
        }
    }
    #[test]
    fn only_other_curves_are_changed() {
        let tone = Tone::new(&Negotiated::default());
        assert!(!tone.needed(Pixel::Bgra8));
        assert!(tone.needed(Pixel::Rgba10Pq));
    }
}
