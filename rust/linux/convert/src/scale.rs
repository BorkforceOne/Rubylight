//! Resizing with a triangle filter, which is bilinear when enlarging and averages all pixels
//! when shrinking.
use crate::kernel::Rgb;

const SHIFT: u32 = 14;

/// The source pixels one target pixel is made of: the first one, and their weights.
struct Axis {
    first: Vec<u32>,
    weights: Vec<i16>,
    taps: usize,
}
impl Axis {
    fn new(from: usize, to: usize) -> Self {
        let ratio = from as f64 / to as f64;
        let reach = ratio.max(1.0);
        let taps = ((2.0 * reach).ceil() as usize + 1).min(from);
        let (mut first, mut weights) = (Vec::with_capacity(to), Vec::with_capacity(to * taps));
        for at in 0..to {
            let centre = (at as f64 + 0.5) * ratio - 0.5;
            let start =
                ((centre - reach).floor() as isize + 1).clamp(0, (from - taps) as isize) as usize;
            let raw: Vec<f64> = (start..start + taps)
                .map(|x| {
                    let mut weight = (1.0 - (x as f64 - centre).abs() / reach).max(0.0);
                    // Pixels beyond the edge repeat the one at the edge.
                    if x == 0 {
                        weight += (1..=reach.ceil() as usize)
                            .map(|out| (1.0 - (-(out as f64) - centre).abs() / reach).max(0.0))
                            .sum::<f64>();
                    }
                    if x == from - 1 {
                        weight += (0..reach.ceil() as usize)
                            .map(|out| {
                                (1.0 - ((from + out) as f64 - centre).abs() / reach).max(0.0)
                            })
                            .sum::<f64>();
                    }
                    weight
                })
                .collect();
            let sum: f64 = raw.iter().sum();
            let mut fixed: Vec<i16> = raw
                .iter()
                .map(|weight| (weight / sum * f64::from(1 << SHIFT)).round() as i16)
                .collect();
            // The weights add up to exactly one, so a flat picture stays as it is.
            let rest = (1 << SHIFT) - fixed.iter().map(|w| i32::from(*w)).sum::<i32>();
            if let Some(largest) = fixed.iter_mut().max() {
                *largest += rest as i16;
            }
            first.push(start as u32);
            weights.extend(fixed);
        }
        Self {
            first,
            weights,
            taps,
        }
    }
    fn weights(&self, at: usize) -> &[i16] {
        &self.weights[at * self.taps..][..self.taps]
    }

    /// Keep the original fixed-point rounding, skipping any zero padding.
    fn active(&self, at: usize) -> (usize, &[i16]) {
        let mut first = self.first[at] as usize;
        let mut weights = self.weights(at);
        while let [0, rest @ ..] = weights {
            first += 1;
            weights = rest;
        }
        while let [rest @ .., 0] = weights {
            weights = rest;
        }
        (first, weights)
    }
}

pub(crate) struct Scaler {
    columns: Axis,
    rows: Axis,
    #[cfg(target_arch = "x86_64")]
    groups: Option<packed::Plan>,
    from_width: usize,
    width: usize,
}
/// Source rows that were already resized to the target's width. Neighbouring target rows need
/// mostly the same ones.
pub(crate) struct Cache {
    unpacked: Rgb,
    rows: Vec<(usize, Rgb)>,
}
impl Scaler {
    pub fn new(from_width: usize, from_height: usize, width: usize, height: usize) -> Self {
        let columns = Axis::new(from_width, width);
        Self {
            #[cfg(target_arch = "x86_64")]
            groups: packed::plan(&columns, from_width),
            columns,
            rows: Axis::new(from_height, height),
            from_width,
            width,
        }
    }
    pub fn cache(&self) -> Cache {
        let width = self.from_width;
        #[cfg(target_arch = "x86_64")]
        let width = if matches!(self.groups, Some(packed::Plan::Wide(_))) {
            0
        } else {
            width
        };
        Cache {
            unpacked: Rgb::new(width),
            rows: (0..self.rows.taps)
                .map(|_| (usize::MAX, Rgb::new(self.width)))
                .collect(),
        }
    }
}

/// A triangle covering at most four source pixels can use two pairs of
/// signed 16-bit multiplies per output. Plan the byte shuffles once per width.
#[cfg(target_arch = "x86_64")]
mod packed {
    use super::{Axis, Rgb, SHIFT};
    use std::arch::x86_64::*;

    // SSSE3 reads separate colour planes. AVX-512BW can select the same
    // pairs of samples directly from the 32-bit capture, skipping a row copy.
    pub(super) enum Plan {
        Narrow(Table<8>),
        Wide(Table<32>),
    }

    // Only plan() can issue a table for a particular CPU feature.
    pub(super) struct Table<const N: usize>(Vec<Group<N>>);

    struct Group<const N: usize> {
        base: usize,
        mask: [u16; N],
        low: [i16; N],
        high: [i16; N],
    }

    pub(super) fn plan(axis: &Axis, width: usize) -> Option<Plan> {
        if is_x86_feature_detected!("avx512bw")
            && let Some(table) = groups(axis, width)
        {
            Some(Plan::Wide(table))
        } else if is_x86_feature_detected!("ssse3") {
            groups(axis, width).map(Plan::Narrow)
        } else {
            None
        }
    }

    fn groups<const N: usize>(axis: &Axis, width: usize) -> Option<Table<N>> {
        let lanes = N / 2;
        let n = axis.first.len();
        if width < N + 2 || n < lanes || axis.taps > 5 {
            return None;
        }
        let mut groups = Vec::with_capacity(n.div_ceil(lanes));
        for x in (0..n).step_by(lanes) {
            // A partial last vector overlaps the one before it.
            let x = x.min(n - lanes);
            let base = (axis.first[x] as usize).min(width - (N + 2));
            let mut group = Group {
                base,
                mask: [0; N],
                low: [0; N],
                high: [0; N],
            };
            for i in 0..lanes {
                let (first, weights) = axis.active(x + i);
                let start = first.min(width - 4);
                // One shuffle selects taps 0,1 and then 2,3 in a second window
                // two pixels to the right. All four must fit in the two windows.
                if start < base || start - base > N - 2 {
                    return None;
                }
                let mut taps = [0; 4];
                let offset = first - start;
                taps.get_mut(offset..offset + weights.len())?
                    .copy_from_slice(weights);
                for j in 0..2 {
                    let word = (start - base + j) as u16;
                    // Byte positions in a u16 plane or word positions in a u32 pixel.
                    group.mask[2 * i + j] = if N == 8 {
                        let byte = (2 * word) as u8;
                        u16::from_le_bytes([byte, byte + 1])
                    } else {
                        2 * word
                    };
                }
                group.low[i * 2..][..2].copy_from_slice(&taps[..2]);
                group.high[i * 2..][..2].copy_from_slice(&taps[2..]);
            }
            groups.push(group);
        }
        Some(Table(groups))
    }

    #[inline(always)]
    pub(super) fn filter(
        plan: &Plan,
        bytes: &[u8],
        layout: crate::Layout,
        unpacked: &mut Rgb,
        out: &mut Rgb,
    ) {
        // SAFETY: plan checks the feature required by each variant.
        unsafe {
            match plan {
                Plan::Narrow(Table(groups)) => {
                    crate::kernel::unpack(bytes, layout, unpacked, 0);
                    narrow(groups, unpacked, out)
                }
                Plan::Wide(Table(groups)) => wide(groups, bytes, layout, out),
            }
        }
    }

    // Samples are at most 10 bits and weights sum to 2^14. Sums fit in i32
    // and packing to signed i16 is lossless.
    #[target_feature(enable = "avx512bw")]
    fn wide(groups: &[Group<32>], from: &[u8], layout: crate::Layout, out: &mut Rgb) {
        let n = out.planes[0].len();
        let [red, green, blue] = &mut out.planes;
        let (low, high) = if layout.blue == 0 {
            (blue, red)
        } else {
            (red, blue)
        };
        let out = [&mut low[..n], &mut green[..n], &mut high[..n]];
        for (i, group) in groups.iter().enumerate() {
            let at = (i * 16).min(n - 16);
            let p = &from[group.base * 4..][..34 * 4];
            // SAFETY: two 128-byte windows at offsets 0 and 8 fit in p. Each
            // mask and weight array has 32 words. The destination holds 16 words.
            unsafe {
                let mask = _mm512_loadu_si512(group.mask.as_ptr().cast());
                // Gather the low and high halves of each pixel from two registers.
                let upper = _mm512_add_epi16(mask, _mm512_set1_epi16(1));
                let pixels = |offset: usize| {
                    let a = _mm512_loadu_si512(p.as_ptr().add(offset).cast());
                    let b = _mm512_loadu_si512(p.as_ptr().add(offset + 64).cast());
                    let lo = _mm512_permutex2var_epi16(a, mask, b);
                    let hi = _mm512_permutex2var_epi16(a, upper, b);
                    if layout.bits == 8 {
                        let byte = _mm512_set1_epi16(255);
                        [
                            _mm512_and_si512(lo, byte),
                            _mm512_srli_epi16::<8>(lo),
                            _mm512_and_si512(hi, byte),
                        ]
                    } else {
                        let ten = _mm512_set1_epi16(1023);
                        // In a 10-bit capture green straddles the two halves.
                        let mid = _mm512_or_si512(
                            _mm512_srli_epi16::<10>(lo),
                            _mm512_slli_epi16::<6>(hi),
                        );
                        [
                            _mm512_and_si512(lo, ten),
                            _mm512_and_si512(mid, ten),
                            _mm512_and_si512(_mm512_srli_epi16::<4>(hi), ten),
                        ]
                    }
                };
                let lo = pixels(0);
                let hi = pixels(8);
                let first = _mm512_loadu_si512(group.low.as_ptr().cast());
                let last = _mm512_loadu_si512(group.high.as_ptr().cast());
                for c in 0..3 {
                    let lower = _mm512_madd_epi16(lo[c], first);
                    let upper = _mm512_madd_epi16(hi[c], last);
                    let sum = _mm512_add_epi32(
                        _mm512_set1_epi32(1 << (SHIFT - 1)),
                        _mm512_add_epi32(lower, upper),
                    );
                    let scaled = _mm512_srai_epi32::<SHIFT>(sum);
                    let dest = &mut out[c][at..][..16];
                    _mm256_storeu_si256(dest.as_mut_ptr().cast(), _mm512_cvtepi32_epi16(scaled));
                }
            }
        }
    }

    #[target_feature(enable = "ssse3")]
    fn narrow(groups: &[Group<8>], from: &Rgb, out: &mut Rgb) {
        let n = out.planes[0].len();
        let width = from.planes[0].len();
        let from = from.planes.each_ref().map(|p| &p[..width]);
        let mut out = out.planes.each_mut().map(|p| &mut p[..n]);
        for (i, group) in groups.iter().enumerate() {
            let at = (i * 4).min(n - 4);
            let start = group.base.min(width - 10);
            for (p, dest) in from.iter().zip(&mut out) {
                let p = &p[start..][..10];
                let dest = &mut dest[at..][..4];
                // SAFETY: two 8-word windows at offsets 0 and 2 fit in p,
                // all table entries are 16 bytes, and dest holds 4 words.
                unsafe {
                    let mask = _mm_loadu_si128(group.mask.as_ptr().cast());
                    let lo = _mm_shuffle_epi8(_mm_loadu_si128(p.as_ptr().cast()), mask);
                    let hi = _mm_shuffle_epi8(_mm_loadu_si128(p.as_ptr().add(2).cast()), mask);
                    let lower = _mm_madd_epi16(lo, _mm_loadu_si128(group.low.as_ptr().cast()));
                    let upper = _mm_madd_epi16(hi, _mm_loadu_si128(group.high.as_ptr().cast()));
                    let sum = _mm_add_epi32(
                        _mm_set1_epi32(1 << (SHIFT - 1)),
                        _mm_add_epi32(lower, upper),
                    );
                    let scaled = _mm_srai_epi32::<{ SHIFT as i32 }>(sum);
                    _mm_storel_epi64(dest.as_mut_ptr().cast(), _mm_packs_epi32(scaled, scaled));
                }
            }
        }
    }
}

#[inline(always)]
fn columns<const TAPS: usize>(axis: &Axis, from: &[u16], out: &mut [u16]) {
    let weights = axis.weights.as_chunks::<TAPS>().0;
    let firsts = axis.first.as_chunks::<8>();
    let whole = firsts.0.len() * 8;
    let one = |first: u32, weights: &[i16; TAPS]| {
        let first = (first as usize).min(from.len() - TAPS);
        let pixels = &from[first..first + TAPS];
        let mut sum = 1 << (SHIFT - 1);
        for tap in 0..TAPS {
            sum += i32::from(pixels[tap]) * i32::from(weights[tap]);
        }
        (sum >> SHIFT) as u16
    };
    for ((out, first), weights) in out[..whole]
        .as_chunks_mut::<8>()
        .0
        .iter_mut()
        .zip(firsts.0)
        .zip(weights.as_chunks::<8>().0)
    {
        for at in 0..8 {
            out[at] = one(first[at], &weights[at]);
        }
    }
    for ((out, first), weights) in out[whole..].iter_mut().zip(firsts.1).zip(&weights[whole..]) {
        *out = one(*first, weights);
    }
}
#[inline(always)]
fn any_columns(axis: &Axis, from: &[u16], out: &mut [u16]) {
    for ((out, first), weights) in out
        .iter_mut()
        .zip(&axis.first)
        .zip(axis.weights.chunks_exact(axis.taps))
    {
        let pixels = &from[*first as usize..][..axis.taps];
        let sum: i32 = pixels
            .iter()
            .zip(weights)
            .map(|(p, w)| i32::from(*p) * i32::from(*w))
            .sum();
        *out = ((sum + (1 << (SHIFT - 1))) >> SHIFT) as u16;
    }
}

/// For the common small filters keep the whole vertical sum in registers.
/// Matching lengths let the compiler vectorize across the output row.
#[inline(always)]
fn blend<const N: usize>(rows: [&[u16]; N], weights: &[i16], out: &mut [u16]) {
    let weights = &weights[..N];
    for row in rows {
        assert_eq!(row.len(), out.len());
    }
    for (x, pixel) in out.iter_mut().enumerate() {
        let mut sum = 1 << (SHIFT - 1);
        for i in 0..N {
            sum += i32::from(rows[i][x]) * i32::from(weights[i]);
        }
        *pixel = (sum >> SHIFT) as u16;
    }
}

/// Makes target row `at` in `out`, from column `left` on.
#[inline(always)]
pub(crate) fn row(
    scaler: &Scaler,
    cache: &mut Cache,
    source: &crate::Raster<'_>,
    layout: crate::Layout,
    at: usize,
    out: &mut Rgb,
    left: usize,
) {
    let (first, weights) = scaler.rows.active(at);
    let taps = scaler.rows.taps;
    for y in first..first + weights.len() {
        let slot = &mut cache.rows[y % taps];
        if slot.0 == y {
            continue;
        }
        slot.0 = y;
        let bytes = source.row(y);
        #[cfg(target_arch = "x86_64")]
        if let Some(groups) = &scaler.groups {
            packed::filter(groups, bytes, layout, &mut cache.unpacked, &mut slot.1);
            continue;
        }
        crate::kernel::unpack(bytes, layout, &mut cache.unpacked, 0);
        for colour in 0..3 {
            let from = &cache.unpacked.planes[colour][..scaler.from_width];
            let out = &mut slot.1.planes[colour][..];
            // With the number of taps known the compiler unrolls the filter.
            match scaler.columns.taps {
                2 => columns::<2>(&scaler.columns, from, out),
                3 => columns::<3>(&scaler.columns, from, out),
                4 => columns::<4>(&scaler.columns, from, out),
                5 => columns::<5>(&scaler.columns, from, out),
                6 => columns::<6>(&scaler.columns, from, out),
                7 => columns::<7>(&scaler.columns, from, out),
                _ => any_columns(&scaler.columns, from, out),
            }
        }
    }
    for colour in 0..3 {
        let out = &mut out.planes[colour][left..left + scaler.width];
        let row = |i: usize| &cache.rows[(first + i) % taps].1.planes[colour][..];
        match weights.len() {
            2 => blend::<2>(std::array::from_fn(row), weights, out),
            3 => blend::<3>(std::array::from_fn(row), weights, out),
            4 => blend::<4>(std::array::from_fn(row), weights, out),
            _ => {
                let mut sums = [0i32; 256];
                for (block, out) in out.chunks_mut(sums.len()).enumerate() {
                    let sums = &mut sums[..out.len()];
                    sums.fill(1 << (SHIFT - 1));
                    for (i, weight) in weights.iter().enumerate() {
                        let row = &row(i)[block * 256..][..out.len()];
                        for (sum, pixel) in sums.iter_mut().zip(row) {
                            *sum += i32::from(*pixel) * i32::from(*weight);
                        }
                    }
                    for (out, sum) in out.iter_mut().zip(&*sums) {
                        *out = (*sum >> SHIFT) as u16;
                    }
                }
            }
        }
    }
}

#[test]
fn scaled_rows_match_scalar_filter_at_edges_and_interior() {
    for code in [
        crate::XRGB8888,
        crate::XBGR8888,
        crate::XRGB2101010,
        crate::XBGR2101010,
    ] {
        check_scaled_rows(crate::Layout::of(code).unwrap());
    }
}

#[cfg(test)]
fn check_scaled_rows(layout: crate::Layout) {
    use crate::{Raster, kernel};

    let kernel = kernel::all()[0];
    // Include tiny inputs, every four- and sixteen-pixel tail, upsampling,
    // exact 2:1 and reductions wide enough to need the general filter.
    for (w, h, width, height) in [
        (2, 1, 5, 3),
        (9, 8, 4, 4),
        (10, 8, 5, 4),
        (11, 7, 6, 8),
        (16, 11, 7, 4),
        (31, 12, 32, 13),
        (31, 12, 49, 18),
        (33, 8, 17, 4),
        (34, 8, 17, 4),
        (64, 12, 48, 9),
        (69, 13, 46, 9),
        (70, 14, 35, 7),
        (1280, 17, 347, 5),
    ]
    .into_iter()
    .chain((24..40).map(|width| (48, 12, width, 9)))
    {
        let bytes: Vec<_> = (0..w * h)
            .flat_map(|i| (i as u32).wrapping_mul(0x9e37_79b9).to_le_bytes())
            .collect();
        let source = Raster::new(&bytes, w * 4, w, h).unwrap();
        let scaler = Scaler::new(w, h, width, height);
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("ssse3") && w >= 10 && w <= width * 2 {
            assert!(scaler.groups.is_some(), "{w} -> {width}");
            if w >= 34 && width >= 16 && is_x86_feature_detected!("avx512bw") {
                assert!(matches!(scaler.groups, Some(packed::Plan::Wide(_))));
            }
        }

        let mut line = Rgb::new(w);
        let mut horizontal: Vec<_> = (0..h).map(|_| Rgb::new(width)).collect();
        for (y, filtered) in horizontal.iter_mut().enumerate() {
            (kernel.unpack)(source.row(y), layout, &mut line, 0);
            for (from, to) in line.planes.iter().zip(&mut filtered.planes) {
                any_columns(&scaler.columns, from, to);
            }
        }
        let mut cache = scaler.cache();
        let mut out = Rgb::new(width + 2);
        for y in 0..height {
            (kernel.scale)(&scaler, &mut cache, &source, layout, y, &mut out, 1);
            let first = scaler.rows.first[y] as usize;
            for (c, plane) in out.planes.iter().enumerate() {
                assert_eq!((plane[0], plane[width + 1]), (0, 0));
                for x in 0..width {
                    let sum: i32 = horizontal[first..]
                        .iter()
                        .zip(scaler.rows.weights(y))
                        .map(|(row, weight)| i32::from(row.planes[c][x]) * i32::from(*weight))
                        .sum();
                    assert_eq!(
                        plane[x + 1],
                        ((sum + (1 << (SHIFT - 1))) >> SHIFT) as u16,
                        "{w}x{h} to {width}x{height}, {c} at {x},{y}"
                    );
                }
            }
        }
    }
}
