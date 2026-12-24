//! HDR transfer and gamut mapping shared by software conversion and shader references.
//! BT.2100 HLG follows Foundation Sunshine (AlkaidLab/foundation-sunshine 880f1ef).
//! ITU-R BT.2446-1 Method B follows its MethodBScRgbToSdr and LimitSdrGamut (9d761ba,
//! PR #1387). Copyright (c) Foundation Sunshine authors, GPL-3.0.
//! Rubylight (RamazanKara, https://github.com/RamazanKara/Rubylight), 2026-12-24:
//! share the reference and tabulate the nonlinear functions for software conversion.

use std::sync::LazyLock;

/// Method B's 1000 nits when unknown, otherwise BT.2100's range for system gamma.
pub fn tone_map_peak(maximum_nits: u16) -> u16 {
    if maximum_nits == 0 {
        1000
    } else {
        maximum_nits.clamp(400, 2000)
    }
}

/// color.hlsl's `hlg` on the CPU, for the tests: BT.2020 display light in
/// scRGB units (1.0 = 80 nits) to the BT.2100 HLG signal, graded for a fixed
/// 1000-nit display (inverse reference OOTF at system gamma 1.2, then the
/// ARIB STD-B67 OETF).
#[cfg(any(test, feature = "test-internals"))]
pub fn hlg(light: [f64; 3]) -> [f64; 3] {
    const A: f64 = 0.17883277;
    let display = light.map(|v| v.max(0.) * 80. / 1000.);
    let y = 0.2627 * display[0] + 0.6780 * display[1] + 0.0593 * display[2];
    display.map(|v| {
        let scene = if y > 0. {
            v * y.powf((1. - 1.2) / 1.2)
        } else {
            0.
        };
        if scene <= 1. / 12. {
            (3. * scene).sqrt()
        } else {
            A * (12. * scene - (1. - 4. * A)).ln() + 0.5 - A * (4. * A).ln()
        }
    })
}
/// The inverse of [`hlg`], color.hlsl's `hlgLight`: scRGB display light for
/// an HLG signal (inverse OETF, then the reference OOTF for 1000 nits).
#[cfg(any(test, feature = "test-internals"))]
pub fn hlg_light(signal: [f64; 3]) -> [f64; 3] {
    let scene = signal.map(|v| {
        let v = v.max(0.);
        if v <= 0.5 {
            v * v / 3.
        } else {
            (((v - 0.55991073) / 0.17883277).exp() + 0.28466892) / 12.
        }
    });
    let y = 0.2627 * scene[0] + 0.6780 * scene[1] + 0.0593 * scene[2];
    if y <= 0. {
        return [0.; 3];
    }
    scene.map(|v| v * y.powf(0.2) * 1000. / 80.)
}
/// color.hlsl's `method_b` on the CPU, for the tests: scRGB (Rec.709, 1.0 =
/// 80 nits) to the SDR signal in the primaries of `color_matrix` (0 SMPTE
/// 170M, 1 BT.709, 2 BT.2020). ITU-R BT.2446-1 Method B, ported from
/// Foundation Sunshine's MethodBScRgbToSdr and LimitSdrGamut
/// (AlkaidLab/foundation-sunshine, commit 9d761ba, PR #1387). Copyright (c)
/// Foundation Sunshine authors, GPL-3.0. For a 1000-nit source, as
/// section 5.2.1 has it; [`method_b_peak`] takes the source's peak.
#[cfg(any(test, feature = "test-internals"))]
pub fn method_b(light: [f64; 3], color_matrix: u8) -> [f64; 3] {
    method_b_peak(light, color_matrix, 1000.)
}
/// [`method_b`] for a source of `peak` nits: the HLG reference OOTF it
/// inverts is a `peak`-nit display's, at BT.2100's system gamma
/// 1.2 + 0.42 log10(peak / 1000), so `peak` maps to SDR white.
#[cfg(any(test, feature = "test-internals"))]
pub fn method_b_peak(light: [f64; 3], color_matrix: u8, peak: f64) -> [f64; 3] {
    let y = luma(light);
    if y <= 0. {
        return [0.; 3];
    }
    let gain = gain(y, peak);
    let mapped = light.map(|v| v * gain);
    gamut(
        mapped,
        color_matrix,
        |v| encode(v * 100.),
        |v| decode(v) / 100.,
    )
    .map(|v| v.max(0.).powf(1. / 2.4))
}

fn luma(light: [f64; 3]) -> f64 {
    0.212639 * light[0] + 0.715169 * light[1] + 0.072192 * light[2]
}

fn gain(y: f64, peak: f64) -> f64 {
    let system_gamma = 1.2 + 0.42 * (peak / 1000.).log10();
    let bridge = 291. * (y * 80. / peak).powf(1. / system_gamma);
    let (knee, width) = (55.0842, 16.44899);
    let nits = if bridge <= knee {
        bridge
    } else {
        knee + width * (1. + (bridge - knee) / width).ln()
    };
    nits / 100. / y
}

type Matrix = [[f64; 3]; 3];
const RGB709_TO_LMS: Matrix = [
    [0.295809355, 0.623101305, 0.081089341],
    [0.156248976, 0.727325725, 0.116425299],
    [0.035135663, 0.156574727, 0.808289610],
];
const LMS_TO_709: Matrix = [
    [6.173362742, -5.320380568, 0.147017826],
    [-1.324311500, 2.560226421, -0.235914921],
    [-0.011816903, -0.264672035, 1.276488938],
];
const LMS_TO_SMPTE_C: Matrix = [
    [6.650457157, -5.807419747, 0.156962590],
    [-1.493468713, 2.762204921, -0.268736208],
    [-0.007513590, -0.260458703, 1.267972293],
];
const TO_SMPTE_C: Matrix = [
    [1.065379, -0.055401, -0.009978],
    [-0.019633, 1.036363, -0.016730],
    [0.001632, 0.004412, 0.993956],
];
#[inline]
fn mul(m: Matrix, v: [f64; 3]) -> [f64; 3] {
    m.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}
fn encode(nits: f64) -> f64 {
    let p = (nits.clamp(0., 10000.) / 10000.).powf(2610. / 16384.);
    ((3424. / 4096. + 2413. / 128. * p) / (1. + 2392. / 128. * p)).powf(2523. / 32.)
}
fn decode(signal: f64) -> f64 {
    let p = signal.clamp(0., 1.).powf(32. / 2523.);
    ((p - 3424. / 4096.).max(0.) / (2413. / 128. - 2392. / 128. * p)).powf(16384. / 2610.) * 10000.
}

fn gamut(
    mapped: [f64; 3],
    color_matrix: u8,
    encode: impl Fn(f64) -> f64,
    decode: impl Fn(f64) -> f64,
) -> [f64; 3] {
    let inside = |c: [f64; 3]| c.iter().all(|v| (0. ..=1.).contains(v));
    // Chroma reduction at constant ICtCp intensity and hue (section 5.2.4).
    let limit = |rgb709: [f64; 3], target: [f64; 3], to_target: Matrix| {
        if inside(target) {
            return target;
        }
        if target.iter().all(|v| *v >= 1.) {
            return [1.; 3];
        }
        let light = mul(RGB709_TO_LMS, rgb709);
        let lms = light.map(&encode);
        let intensity = (lms[0] + lms[1]) * 0.5;
        if intensity >= 0.50807842 {
            return [1.; 3];
        }
        let (mut lo, mut hi, mut outer) = (0., 1., target);
        let mut inner = [decode(intensity); 3];
        for _ in 0..5 {
            let mid = (lo + hi) * 0.5;
            let linear = lms.map(|v| decode(intensity + (v - intensity) * mid));
            let candidate = mul(to_target, linear);
            if inside(candidate) {
                (lo, inner) = (mid, candidate);
            } else {
                (hi, outer) = (mid, candidate);
            }
        }
        if hi == 1. && light.iter().any(|v| *v < 0.) {
            return target.map(|v| v.clamp(0., 1.));
        }
        // Where the chord from inside to outside meets the cube.
        let reach = (0..3).fold(1.0_f64, |reach, i| {
            let chord = outer[i] - inner[i];
            if outer[i] > 1. {
                reach.min((1. - inner[i]) / chord)
            } else if outer[i] < 0. {
                reach.min(-inner[i] / chord)
            } else {
                reach
            }
        });
        std::array::from_fn(|i| {
            (inner[i] + (outer[i] - inner[i]) * reach.clamp(0., 1.)).clamp(0., 1.)
        })
    };
    let mut sdr = limit(mapped, mapped, LMS_TO_709);
    if color_matrix == 0 {
        sdr = limit(sdr, mul(TO_SMPTE_C, sdr), LMS_TO_SMPTE_C);
    } else if color_matrix == 2 {
        sdr = mul(BT709_TO_2020, sdr);
    }
    sdr
}
/// color.hlsl's `gamut2020` and `gamut709`.
const BT709_TO_2020: [[f64; 3]; 3] = [
    [0.627404, 0.329283, 0.043313],
    [0.069097, 0.919540, 0.011362],
    [0.016391, 0.088013, 0.895595],
];
const BT2020_TO_709: [[f64; 3]; 3] = [
    [1.660491, -0.587641, -0.072850],
    [-0.124550, 1.132900, -0.008349],
    [-0.018151, -0.100579, 1.118730],
];
/// color.hlsl's `load` for a tone-mapped PQ capture on the CPU, for the
/// tests: 10-bit PQ codes of BT.2020 light to scRGB (`gamut709(depq(rgb) *
/// 125)`), which [`method_b`] then maps as it does an FP16 capture.
#[cfg(any(test, feature = "test-internals"))]
pub fn pq_scrgb(codes: [u16; 3]) -> [f64; 3] {
    mul(
        BT2020_TO_709,
        codes.map(|code| decode(f64::from(code) / 1023.) / 80.),
    )
}
/// The 10-bit PQ codes of scRGB `light` in BT.2020, as an HDR10 desktop
/// hands them over; light outside BT.2020 clips.
#[cfg(any(test, feature = "test-internals"))]
pub fn scrgb_pq10(light: [f32; 3]) -> [u16; 3] {
    mul(BT709_TO_2020, light.map(f64::from)).map(|v| (encode(v * 80.) * 1023.).round() as u16)
}

// Shared by HDR cursors and tone mapping. An SDR-only stream never initializes them.
struct Pq {
    light: [f64; 1024],
    signal: Curve,
    srgb: [f64; 256],
}
static PQ: LazyLock<Pq> = LazyLock::new(|| Pq {
    light: std::array::from_fn(|i| decode(i as f64 / 1023.) / 80.),
    signal: Curve::new(|v| encode(v * v * 10000.)),
    srgb: std::array::from_fn(|i| {
        let v = i as f64 / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    }),
});

/// Composite an sRGB cursor with straight alpha onto a BT.2020 PQ desktop, in linear light.
pub fn blend_pq10(under: [u32; 3], [r, g, b, a]: [u8; 4], white_nits: f32) -> [u32; 3] {
    let pq = &*PQ;
    let alpha = f64::from(a) / 255.;
    let cursor = mul(BT709_TO_2020, [r, g, b].map(|v| pq.srgb[usize::from(v)]));
    let white = f64::from(white_nits) / 80.;
    std::array::from_fn(|i| {
        let light =
            cursor[i] * white * alpha + pq.light[under[i].min(1023) as usize] * (1. - alpha);
        (pq.signal.at((light * (80. / 10000.)).clamp(0., 1.).sqrt()) * 1023.).round() as u32
    })
}

/// A PQ desktop supplies ten-bit samples. Cache its exact decoding and the transfer curves,
/// but keep the same hue-preserving gamut intersection as the high-precision reference.
pub struct MethodB {
    peak: u16,
    matrix: u8,
    source: &'static Pq,
    scale: Curve,
    value: Vec<u16>,
    inverse: &'static Curve,
}

const STEPS: usize = 8192;

// A segment per interval makes PQ decoding during gamut bisection one lookup and a multiply-add.
struct Curve(Box<[[f64; 2]; STEPS + 1]>);
impl Curve {
    fn new(sample: impl Fn(f64) -> f64) -> Self {
        let mut next = sample(0.);
        let lines = (0..=STEPS)
            .map(|i| {
                let at = next;
                next = sample((i + 1).min(STEPS) as f64 / STEPS as f64);
                let slope = next - at;
                [at - slope * i as f64, slope]
            })
            .collect::<Vec<_>>();
        Self(lines.try_into().unwrap())
    }

    #[inline]
    fn at(&self, unit: f64) -> f64 {
        let at = unit * STEPS as f64;
        let [origin, slope] = self.0[(at as u32).min(STEPS as u32) as usize];
        origin + at * slope
    }
}

impl MethodB {
    /// For an SDR destination in SMPTE 170M (0), BT.709 (1) or BT.2020 (2).
    pub fn new(peak: u16, matrix: u8, bits: u32) -> Self {
        static INVERSE: LazyLock<Curve> = LazyLock::new(|| Curve::new(|v| decode(v) / 100.));
        let peak = tone_map_peak(peak);
        let max = if bits == 10 { 1023. } else { 255. };
        // Space samples in the square root of the light for accuracy near black.
        let unit = |i: usize| i as f64 / STEPS as f64;
        let light = |i| unit(i).powi(2);
        Self {
            peak,
            matrix,
            source: &PQ,
            scale: Curve::new(|v| gain(v.max(1. / STEPS as f64).powi(2) * 125., peak.into())),
            value: (0..=STEPS)
                .map(|i| (light(i).powf(1. / 2.4) * max).round() as u16)
                .collect(),
            inverse: &INVERSE,
        }
    }

    pub fn peak(&self) -> u16 {
        self.peak
    }

    /// Convert one HDR10 RGB sample to the target SDR codes.
    #[inline]
    pub fn map(&self, codes: [u32; 3]) -> [u16; 3] {
        let rgb = mul(
            BT2020_TO_709,
            codes.map(|v| self.source.light[v.min(1023) as usize]),
        );
        let gain = self.scale.at((luma(rgb).max(0.) * (80. / 10000.)).sqrt());
        let mapped = rgb.map(|v| v * gain);
        let sdr = gamut(
            mapped,
            self.matrix,
            |v| self.source.signal.at((v.max(0.) * (100. / 10000.)).sqrt()),
            |code| self.inverse.at(code),
        );
        sdr.map(|v| self.value[(v.clamp(0., 1.).sqrt() * STEPS as f64 + 0.5) as u32 as usize])
    }
}
