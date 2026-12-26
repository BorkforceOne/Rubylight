//! The arithmetic, one row at a time, written so that the compiler turns it into SIMD.
use crate::{Format, Layout, Matrix, Target, scale};

/// Fixed-point bits. A 10-bit result takes 10 more, which leaves the sign bit free.
const SHIFT: u32 = 20;
/// [`Rows::halve`] sums eight pixels' worth.
const HALVED: f64 = 8.0;

pub(crate) struct Coefficients {
    luma: [i32; 3],
    luma_offset: i32,
    chroma: [[i32; 3]; 2],
    half_chroma: [[i32; 3]; 2],
    chroma_offset: i32,
    max: i32,
}
impl Coefficients {
    pub fn new(target: &Target, source_bits: u32) -> Self {
        let (kr, kb) = match target.matrix {
            Matrix::Bt601 => (0.299, 0.114),
            Matrix::Bt709 => (0.2126, 0.0722),
            Matrix::Bt2020 => (0.2627, 0.0593),
        };
        let kg = 1.0 - kr - kb;
        let bits = if target.format.bytes_per_sample() == 1 {
            8
        } else {
            10
        };
        let step = f64::from(1u32 << (bits - 8));
        let max = f64::from((1u32 << bits) - 1);
        let (luma_range, chroma_range, black) = if target.full_range {
            (max, max, 0.0)
        } else {
            (219.0 * step, 224.0 * step, 16.0 * step)
        };
        let unit = f64::from(1u32 << SHIFT) / f64::from((1u32 << source_bits) - 1);
        let fixed = |value: f64, range: f64| (value * range * unit).round() as i32;
        let u = [-kr / (2.0 * (1.0 - kb)), -kg / (2.0 * (1.0 - kb)), 0.5];
        let v = [0.5, -kg / (2.0 * (1.0 - kr)), -kb / (2.0 * (1.0 - kr))];
        // Grey must stay grey: rounding must not leave a rest in the sum of a chroma row.
        let balanced = |row: [f64; 3], range: f64, one: usize| {
            let mut row = row.map(|c| fixed(c, range));
            row[one] -= row.iter().sum::<i32>();
            row
        };
        let offset = |value: f64| ((value * f64::from(1u32 << SHIFT)) as i32) + (1 << (SHIFT - 1));
        Self {
            luma: [kr, kg, kb].map(|c| fixed(c, luma_range)),
            luma_offset: offset(black),
            chroma: [balanced(u, chroma_range, 2), balanced(v, chroma_range, 0)],
            half_chroma: [
                balanced(u, chroma_range / HALVED, 2),
                balanced(v, chroma_range / HALVED, 0),
            ],
            chroma_offset: offset(f64::from(1u32 << (bits - 1))),
            max: max as i32,
        }
    }
}

/// A row of pixels, one slice per colour.
pub(crate) struct Rgb {
    pub planes: [Vec<u16>; 3],
}
impl Rgb {
    pub fn new(width: usize) -> Self {
        Self {
            planes: std::array::from_fn(|_| vec![0; width]),
        }
    }
    pub fn clear(&mut self, from: usize, to: usize) {
        for plane in &mut self.planes {
            plane[from..to].fill(0);
        }
    }
}

/// Two rows of the picture and the row of chroma samples between them.
pub(crate) struct Rows {
    lines: [Rgb; 2],
    halved: Rgb,
}
impl Rows {
    pub fn new(width: usize) -> Self {
        Self {
            lines: [Rgb::new(width), Rgb::new(width)],
            halved: Rgb::new(width.div_ceil(2)),
        }
    }
    pub fn line(&mut self, at: usize) -> &mut Rgb {
        &mut self.lines[at]
    }
    pub fn halve(&mut self, kernel: Kernel) {
        for colour in 0..3 {
            (kernel.halve)(
                &self.lines[0].planes[colour],
                &self.lines[1].planes[colour],
                &mut self.halved.planes[colour],
            );
        }
    }
}

#[inline(always)]
pub(crate) fn unpack(from: &[u8], layout: Layout, to: &mut Rgb, left: usize) {
    let mask = (1u32 << layout.bits) - 1;
    let width = from.len() / 4;
    for (plane, shift) in to
        .planes
        .iter_mut()
        .zip([layout.red, layout.green, layout.blue])
    {
        let plane = &mut plane[left..left + width];
        for (out, pixel) in plane.iter_mut().zip(from.as_chunks::<4>().0) {
            *out = ((u32::from_le_bytes(*pixel) >> shift) & mask) as u16;
        }
    }
}

/// `(1 2 1)` around every even column, of both rows.
#[inline(always)]
fn halve(upper: &[u16], lower: &[u16], out: &mut [u16]) {
    let width = upper.len().min(lower.len());
    let upper = &upper[..width];
    let lower = &lower[..width];
    let sum = |x: usize| upper[x] + lower[x];
    let last = width - 1;
    // At either edge repeat a missing neighbour.
    out[0] = 3 * sum(0) + sum(1.min(last));
    for (i, pixel) in out[..width / 2].iter_mut().enumerate().skip(1) {
        let x = 2 * i;
        *pixel = sum(x - 1) + 2 * sum(x) + sum(x + 1);
    }
    if width > 1 && width % 2 == 1 {
        out[width / 2] = sum(last - 1) + 3 * sum(last);
    }
}

/// Feed the destination directly. Interleaved chroma reuses each RGB sample for U and V.
#[inline(always)]
fn pixels(rgb: &Rgb) -> impl Iterator<Item = [i32; 3]> {
    let [red, green, blue] = &rgb.planes;
    red.iter()
        .zip(green)
        .zip(blue)
        .map(|((&r, &g), &b)| [i32::from(r), i32::from(g), i32::from(b)])
}

#[inline(always)]
fn mix([r, g, b]: [i32; 3], c: &[i32; 3], offset: i32, max: i32) -> u16 {
    let value = r * c[0] + g * c[1] + b * c[2];
    ((value + offset) >> SHIFT).clamp(0, max) as u16
}

#[inline(always)]
fn plane(rgb: &Rgb, c: &[i32; 3], offset: i32, max: i32, format: Format, out: &mut [u8]) {
    let samples = pixels(rgb).map(|pixel| mix(pixel, c, offset, max));
    if format.bytes_per_sample() == 1 {
        for (out, value) in out.iter_mut().zip(samples) {
            *out = value as u8;
        }
    } else {
        let shift = if matches!(format, Format::P010 | Format::I410Msb) {
            6
        } else {
            0
        };
        for (out, value) in out.as_chunks_mut::<2>().0.iter_mut().zip(samples) {
            *out = (value << shift).to_le_bytes();
        }
    }
}
#[inline(always)]
fn luma(rgb: &mut Rgb, c: &Coefficients, format: Format, out: &mut [u8]) {
    plane(rgb, &c.luma, c.luma_offset, c.max, format, out);
}
#[inline(always)]
fn full_chroma(rgb: &mut Rgb, c: &Coefficients, format: Format, which: usize, out: &mut [u8]) {
    plane(rgb, &c.chroma[which], c.chroma_offset, c.max, format, out);
}
#[inline(always)]
fn half_chroma(rows: &Rows, c: &Coefficients, format: Format, which: usize, out: &mut [u8]) {
    plane(
        &rows.halved,
        &c.half_chroma[which],
        c.chroma_offset,
        c.max,
        format,
        out,
    );
}
#[inline(always)]
fn pair(rows: &Rows, c: &Coefficients, format: Format, out: &mut [u8]) {
    let pairs = pixels(&rows.halved).map(|pixel| {
        (
            mix(pixel, &c.half_chroma[0], c.chroma_offset, c.max),
            mix(pixel, &c.half_chroma[1], c.chroma_offset, c.max),
        )
    });
    if format.bytes_per_sample() == 1 {
        for (out, (u, v)) in out.as_chunks_mut::<2>().0.iter_mut().zip(pairs) {
            *out = (u | v << 8).to_le_bytes();
        }
    } else {
        for (out, (u, v)) in out.as_chunks_mut::<4>().0.iter_mut().zip(pairs) {
            *out = (u32::from(u) << 6 | u32::from(v) << 22).to_le_bytes();
        }
    }
}

type Scale =
    fn(&scale::Scaler, &mut scale::Cache, &crate::Raster<'_>, Layout, usize, &mut Rgb, usize);

#[derive(Clone, Copy)]
pub(crate) struct Kernel {
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the tests name the kernel they compare")
    )]
    pub name: &'static str,
    pub unpack: fn(&[u8], Layout, &mut Rgb, usize),
    pub scale: Scale,
    pub halve: fn(&[u16], &[u16], &mut [u16]),
    pub luma: fn(&mut Rgb, &Coefficients, Format, &mut [u8]),
    pub full_chroma: fn(&mut Rgb, &Coefficients, Format, usize, &mut [u8]),
    pub half_chroma: fn(&Rows, &Coefficients, Format, usize, &mut [u8]),
    pub pair: fn(&Rows, &Coefficients, Format, &mut [u8]),
}

/// The functions above compiled for one set of CPU features.
macro_rules! variant {
    ($kernel:ident, $name:literal, $(#[$attribute:meta])*) => {
        #[allow(unused_unsafe)]
        fn $kernel() -> Kernel {
            // SAFETY (all): `best` and the tests pick a kernel only on a CPU with its features.
            Kernel {
                name: $name,
                unpack: |a, b, c, d| {
                    $(#[$attribute])*
                    fn inner(a: &[u8], b: Layout, c: &mut Rgb, d: usize) { unpack(a, b, c, d) }
                    unsafe { inner(a, b, c, d) }
                },
                scale: |a, b, c, d, e, f, g| {
                    $(#[$attribute])*
                    fn inner(a: &scale::Scaler, b: &mut scale::Cache, c: &crate::Raster<'_>,
                             d: Layout, e: usize, f: &mut Rgb, g: usize) {
                        scale::row(a, b, c, d, e, f, g)
                    }
                    unsafe { inner(a, b, c, d, e, f, g) }
                },
                halve: |a, b, c| {
                    $(#[$attribute])*
                    fn inner(a: &[u16], b: &[u16], c: &mut [u16]) { halve(a, b, c) }
                    unsafe { inner(a, b, c) }
                },
                luma: |a, b, c, d| {
                    $(#[$attribute])*
                    fn inner(a: &mut Rgb, b: &Coefficients, c: Format, d: &mut [u8]) { luma(a, b, c, d) }
                    unsafe { inner(a, b, c, d) }
                },
                full_chroma: |a, b, c, d, e| {
                    $(#[$attribute])*
                    fn inner(a: &mut Rgb, b: &Coefficients, c: Format, d: usize, e: &mut [u8]) {
                        full_chroma(a, b, c, d, e)
                    }
                    unsafe { inner(a, b, c, d, e) }
                },
                half_chroma: |a, b, c, d, e| {
                    $(#[$attribute])*
                    fn inner(a: &Rows, b: &Coefficients, c: Format, d: usize, e: &mut [u8]) {
                        half_chroma(a, b, c, d, e)
                    }
                    unsafe { inner(a, b, c, d, e) }
                },
                pair: |a, b, c, d| {
                    $(#[$attribute])*
                    fn inner(a: &Rows, b: &Coefficients, c: Format, d: &mut [u8]) { pair(a, b, c, d) }
                    unsafe { inner(a, b, c, d) }
                },
            }
        }
    };
}
variant!(portable, "portable",);
#[cfg(target_arch = "x86_64")]
variant!(avx2, "avx2", #[target_feature(enable = "avx2")]);
#[cfg(target_arch = "x86_64")]
variant!(avx512, "avx512", #[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512dq")]);

/// Every kernel this CPU can run, the best one last.
pub(crate) fn all() -> Vec<Kernel> {
    #[allow(unused_mut)]
    let mut kernels = vec![portable()];
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") {
            kernels.push(avx2());
        }
        if is_x86_feature_detected!("avx512f")
            && is_x86_feature_detected!("avx512bw")
            && is_x86_feature_detected!("avx512vl")
            && is_x86_feature_detected!("avx512dq")
        {
            kernels.push(avx512());
        }
    }
    kernels
}
pub(crate) fn best() -> Kernel {
    all().pop().unwrap_or_else(portable)
}
