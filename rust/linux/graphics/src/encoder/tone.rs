//! Between the curves of SDR and HDR, for pictures that are not what the stream carries: an SDR
//! desktop in an HDR stream and the other way round. Shared-memory capture and software encoders.
//! The HLG reference is color.hlsl, following Foundation Sunshine (AlkaidLab/foundation-sunshine
//! 880f1ef, Foundation Sunshine authors, GPL-3.0). HDR10 to SDR uses the shared
//! BT.2446-1 Method B implementation (Foundation Sunshine 9d761ba, PR #1387).
use crate::capture::Pixel;
use butterpollo_media_policy::{hdr::color::MethodB, rtsp::Negotiated};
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
}
pub(super) struct Tone {
    to: Transfer,
    bits: u32,
    matrix: u8,
    method_b: Option<MethodB>,
    tables: Option<Tables>,
    /// For pictures past [`ONE_THREAD`]. It ends with the encoder, where Rayon's global pool would
    /// keep a thread for every core until the host exits. `Some(None)`: its threads did not start.
    pool: Option<Option<rayon::ThreadPool>>,
}
/// The codec probe's pictures and smaller ones are not worth starting threads for.
const ONE_THREAD: usize = 640 * 480;
fn pool(kept: &mut Option<Option<rayon::ThreadPool>>, pixels: usize) -> Option<&rayon::ThreadPool> {
    if pixels <= ONE_THREAD {
        return None;
    }
    kept.get_or_insert_with(|| {
        rayon::ThreadPoolBuilder::new()
            .thread_name(|index| format!("tone-map-{index}"))
            .build()
            .ok()
    })
    .as_ref()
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
            matrix: stream.color_matrix(),
            method_b: None,
            tables: None,
            pool: None,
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
    /// The panel and the pointer are both sRGB. For HDR and wide SDR the shader blends
    /// in linear light before the common gamut and transfer conversion.
    pub fn blend_menu(&self, below: &mut [u8; 4], cursor: [u8; 4]) {
        match cursor[3] {
            0 => {}
            255 => *below = cursor,
            alpha => {
                let a = f32::from(alpha) / 255.;
                for (to, from) in below[..3].iter_mut().zip(cursor) {
                    let (lo, hi) = (f32::from(*to), f32::from(from));
                    *to = if self.to == Transfer::Sdr {
                        lo + a * (hi - lo)
                    } else {
                        let lo = srgb_light(lo / 255.);
                        srgb_value(lo + a * (srgb_light(hi / 255.) - lo)) * 255.
                    }
                    .round() as u8;
                }
            }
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
        source: Option<&convert::Raster<'_>>,
    ) -> u32 {
        let kept = self
            .tables
            .take()
            .filter(|tables| tables.from == from && tables.white == white);
        let tables = self
            .tables
            .insert(kept.unwrap_or_else(|| Tables::new(from, white, self.to, self.bits)));
        let matrix = if from != Pixel::Rgba10Pq {
            Some(&TO_2020)
        } else if self.to == Transfer::Sdr {
            Some(&TO_709)
        } else {
            None
        };
        let bits = self.bits;
        let pool = pool(&mut self.pool, bytes.len() / 4);
        transform(pool, bytes, stride, fourcc, bits, source, |colour| {
            tables.pixel(colour, matrix, bits)
        })
    }

    /// The display peak can change on an existing stream.
    pub fn map(
        &mut self,
        bytes: &mut [u8],
        stride: usize,
        fourcc: u32,
        peak: u16,
        source: &convert::Raster<'_>,
    ) -> u32 {
        if self.method_b.as_ref().is_none_or(|m| m.peak() != peak) {
            self.method_b = Some(MethodB::new(peak, self.matrix, self.bits));
        }
        let mapper = self.method_b.as_ref().unwrap();
        let bits = self.bits;
        let pool = pool(&mut self.pool, bytes.len() / 4);
        transform(pool, bytes, stride, fourcc, bits, Some(source), |colour| {
            let [r, g, b] = mapper.map(colour).map(u32::from);
            r << (2 * bits) | g << bits | b
        })
    }
}

/// Apply a transfer to the capture, or in place to the menu; on this thread without a `pool`.
fn transform(
    pool: Option<&rayon::ThreadPool>,
    bytes: &mut [u8],
    stride: usize,
    fourcc: u32,
    out_bits: u32,
    source: Option<&convert::Raster<'_>>,
    map: impl Fn([u32; 3]) -> u32 + Sync,
) -> u32 {
    let ten = matches!(
        fourcc,
        convert::XRGB2101010 | convert::ARGB2101010 | convert::XBGR2101010 | convert::ABGR2101010
    );
    let (bits, mask) = if ten { (10, 0x3ff) } else { (8, 0xff) };
    let red_low = matches!(
        fourcc,
        convert::XBGR8888 | convert::ABGR8888 | convert::XBGR2101010 | convert::ABGR2101010
    );
    // The table has ten bits a value.
    let widen = |value: u32| if ten { value } else { value << 2 | value >> 6 };
    let convert_row = |(y, row): (usize, &mut [u8])| {
        // Desktops repeat the same colour a lot.
        let mut last = (0u32, map([0; 3]));
        let mut change = |pixel| {
            let value = u32::from_le_bytes(pixel) & ((1 << (3 * bits)) - 1);
            if value != last.0 {
                let (low, high) = (value & mask, value >> (2 * bits) & mask);
                let (red, blue) = if red_low { (low, high) } else { (high, low) };
                let colour = [red, value >> bits & mask, blue].map(widen);
                last = (value, map(colour));
            }
            last.1.to_le_bytes()
        };
        let pixels = row.as_chunks_mut::<4>().0;
        if let Some(input) = source {
            let from = input.row(y).as_chunks::<4>().0;
            for (to, &old) in pixels.iter_mut().zip(from) {
                *to = change(old);
            }
        } else {
            for pixel in pixels {
                *pixel = change(*pixel);
            }
        }
    };
    match pool {
        Some(pool) => pool.install(|| {
            bytes
                .par_chunks_mut(stride)
                .enumerate()
                .for_each(convert_row)
        }),
        None => bytes.chunks_mut(stride).enumerate().for_each(convert_row),
    }
    if out_bits == 10 {
        convert::XRGB2101010
    } else {
        convert::XRGB8888
    }
}
impl Tables {
    fn new(from: Pixel, white: f32, to: Transfer, bits: u32) -> Self {
        let peak = match to {
            Transfer::Sdr | Transfer::WideSdr => white,
            Transfer::Pq => 10_000.,
            Transfer::Hlg => 1000.,
        };
        let level = |index: usize| index as f32 / 1023.;
        let root = |index: usize| (index as f32 / (STEPS - 1) as f32).powi(2);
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
            value: (0..STEPS)
                .map(|index| {
                    let light = root(index);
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
            let index = v.max(0.).sqrt() * (STEPS - 1) as f32;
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
                Some(&convert::Raster::new(&colour.to_le_bytes(), 4, 1, 1).unwrap()),
            );
            // BT.2408: 203 nits are 75 percent of HLG.
            let reference = butterpollo_media_policy::hdr::color::hlg([203.0 / 80.0; 3]);
            let white = u32::from_le_bytes(bytes) & 1023;
            assert!(white.abs_diff(767) < 3);
            assert!(white.abs_diff((reference[0] * 1023.0).round() as u32) < 3);
        }
    }
    #[test]
    fn method_b_tracks_peak_and_output_primaries() {
        use butterpollo_media_policy::hdr::color::{method_b_peak, pq_scrgb};
        let samples = [
            [0u16; 3],
            [520; 3],
            [748; 3],
            [500, 300, 180],
            [150, 540, 750],
        ];
        let bytes = samples.map(|[r, g, b]| {
            (u32::from(r) | u32::from(g) << 10 | u32::from(b) << 20).to_le_bytes()
        });
        let source = convert::Raster::new(bytes.as_flattened(), 20, 5, 1).unwrap();
        for matrix in 0..=2 {
            let mut tone = Tone::new(&Negotiated {
                csc_mode: matrix * 2,
                sdr_10bit: true,
                ..Default::default()
            });
            for peak in [400, 1000, 2000] {
                let mut out = [[0; 4]; 5];
                tone.map(
                    out.as_flattened_mut(),
                    20,
                    convert::XBGR2101010,
                    peak,
                    &source,
                );
                for (codes, pixel) in samples.into_iter().zip(out) {
                    let expected = method_b_peak(pq_scrgb(codes), matrix, peak.into());
                    let got = u32::from_le_bytes(pixel);
                    for (shift, channel) in [20, 10, 0].into_iter().zip(expected) {
                        assert!(
                            (got >> shift & 1023u32).abs_diff((channel * 1023.).round() as u32)
                                <= 1
                        );
                    }
                }
            }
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
    fn only_large_pictures_start_threads_and_they_look_the_same() {
        let stream = Negotiated {
            hdr: true,
            ..Negotiated::default()
        };
        let run = |tone: &mut Tone, width: usize, height: usize| {
            let mut bytes: Vec<u8> = (0..width * height)
                .flat_map(|at| ((at % width * 7919) as u32).to_le_bytes())
                .collect();
            tone.run(
                &mut bytes,
                width * 4,
                convert::XRGB8888,
                Pixel::Bgra8,
                203.,
                None,
            );
            bytes
        };
        let mut tone = Tone::new(&stream);
        let probe = run(&mut tone, 640, 480);
        assert!(tone.pool.is_none());
        let large = run(&mut tone, 640, 960);
        assert!(matches!(tone.pool, Some(Some(_))));
        assert!(large[..probe.len()] == probe && large[probe.len()..] == probe);
        // Threads that did not start are not tried again for every picture.
        tone.pool = Some(None);
        assert!(run(&mut tone, 640, 960) == large);
        assert!(matches!(tone.pool, Some(None)));
    }
    #[test]
    fn only_other_curves_are_changed() {
        let tone = Tone::new(&Negotiated::default());
        assert!(!tone.needed(Pixel::Bgra8));
        assert!(tone.needed(Pixel::Rgba10Pq));
    }
}
