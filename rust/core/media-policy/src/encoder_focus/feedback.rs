//! Block QP feedback and the mirrored probe shared by AMF, NVENC and x264.
use super::{Reason, Support};

/// The probe map must move the unimportant half at least this many QP above
/// the important half ([`Q_INDEX_SCALE`] times as many AV1 q-index steps).
pub const ROI_MIN_DELTA: f32 = 2.0;
/// AV1 feedback is q-index (0..=255), about four steps per QP.
pub const Q_INDEX_SCALE: f32 = 4.0;
/// Probe frames before the measured ones, the first an IDR, so rate control settles.
pub const PROBE_WARMUP: u32 = 4;
/// Measured probe frames with the left half important, then as many with the right.
pub const PROBE_FRAMES: u32 = 3;

/// One u32 per block, row by row. In a QP map, 0 marks a block the driver
/// returned no QP for.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub width: u32,
    pub height: u32,
    pub values: Vec<u32>,
}

/// No map during warm-up, then the left half at ten and the right at zero,
/// then the opposite. An odd middle column changes sides but is never scored.
pub fn probe_map((width, height): (u32, u32), frame: u32) -> Option<Grid> {
    (frame >= PROBE_WARMUP).then(|| {
        let left = frame < PROBE_WARMUP + PROBE_FRAMES;
        let values = (0..width * height)
            .map(|index| {
                if (index % width < width / 2) == left {
                    10
                } else {
                    0
                }
            })
            .collect();
        Grid {
            width,
            height,
            values,
        }
    })
}

/// Mean of the right half's blocks minus the left half's; an odd middle
/// column and blocks without a QP count for neither.
pub fn half_delta(grid: &Grid) -> Option<f32> {
    let half = grid.width / 2;
    let (mut left, mut right) = ((0f64, 0u32), (0f64, 0u32));
    for (index, &value) in grid.values.iter().enumerate() {
        let x = index as u32 % grid.width.max(1);
        let side = if value == 0 {
            continue;
        } else if x < half {
            &mut left
        } else if x >= grid.width - half {
            &mut right
        } else {
            continue;
        };
        side.0 += f64::from(value);
        side.1 += 1;
    }
    (left.1 > 0 && right.1 > 0)
        .then(|| (right.0 / f64::from(right.1) - left.0 / f64::from(left.1)) as f32)
}
/// Mean QP of the least important blocks minus the most important, with
/// each QP block placed on the importance grid; `None` for a uniform map.
/// Blocks without a QP count for neither.
pub fn importance_delta(qp: &Grid, importance: &Grid) -> Option<f32> {
    let low = *importance.values.iter().min()?;
    let high = *importance.values.iter().max()?;
    if low == high || qp.width == 0 || qp.height == 0 {
        return None;
    }
    let (mut lows, mut highs) = ((0f64, 0u32), (0f64, 0u32));
    for (index, &value) in qp.values.iter().enumerate() {
        if value == 0 {
            continue;
        }
        let (x, y) = (index as u32 % qp.width, index as u32 / qp.width);
        let at = (y * importance.height / qp.height) * importance.width
            + x * importance.width / qp.width;
        let side = match importance.values.get(at as usize) {
            Some(&v) if v == low => &mut lows,
            Some(&v) if v == high => &mut highs,
            _ => continue,
        };
        side.0 += f64::from(value);
        side.1 += 1;
    }
    (lows.1 > 0 && highs.1 > 0)
        .then(|| (lows.0 / f64::from(lows.1) - highs.0 / f64::from(highs.1)) as f32)
}

/// The startup check's result for one codec and bit depth.
#[derive(Clone, Debug, PartialEq)]
pub struct Probe {
    pub support: Support,
    /// The map's effect: half of the right-minus-left mean QP (AV1 q-index)
    /// with the left half important minus the same with the right half
    /// important, so a difference the picture itself makes cancels.
    pub qp_delta: Option<f32>,
    /// The mean of the two: the right-minus-left difference the picture and
    /// encoder make whatever the map.
    pub control_delta: Option<f32>,
    /// The feedback map's size in blocks.
    pub feedback_grid: Option<(u32, u32)>,
}
impl Probe {
    pub fn unsupported(reason: Reason, message: impl Into<String>) -> Self {
        Self {
            support: Support::Unsupported {
                reason,
                message: message.into(),
            },
            qp_delta: None,
            control_delta: None,
            feedback_grid: None,
        }
    }
}
/// The map's effect and the picture's own difference from the mean
/// right-minus-left differences with the left half important and with the
/// right half important.
pub fn effect(
    left_important: Option<f32>,
    right_important: Option<f32>,
) -> (Option<f32>, Option<f32>) {
    match (left_important, right_important) {
        (Some(left), Some(right)) => (Some((left - right) / 2.0), Some((left + right) / 2.0)),
        _ => (None, None),
    }
}
/// The probe's verdict from the map's measured effect.
pub fn verdict(codec: u8, effect: Option<f32>) -> Support {
    let (scale, unit) = if codec == 2 {
        (Q_INDEX_SCALE, "q-index")
    } else {
        (1.0, "QP")
    };
    let unsupported = |message: String| Support::Unsupported {
        reason: Reason::CodecUnsupported,
        message,
    };
    let Some(effect) = effect else {
        return unsupported(
            "the driver returned no block QP map, so ROI cannot be verified".into(),
        );
    };
    if effect >= ROI_MIN_DELTA * scale {
        Support::Verified { delta: effect }
    } else {
        unsupported(format!(
            "the ROI map moved {unit} by {effect:+.1}, under the {:+.1} required",
            ROI_MIN_DELTA * scale
        ))
    }
}
/// The focus probe's verdict from its QP grids, in frame order: the first
/// half with the left half important, the rest mirrored. Missing grids
/// leave the effect unknown, which is `Unsupported`.
pub fn probe_verdict(codec: u8, grids: Vec<Grid>) -> Probe {
    let mean = |grids: &[Grid]| -> Option<f32> {
        let deltas = grids.iter().map(half_delta).collect::<Option<Vec<_>>>()?;
        (!deltas.is_empty()).then(|| deltas.iter().sum::<f32>() / deltas.len() as f32)
    };
    let (qp_delta, control_delta) = if grids.len() == 2 * PROBE_FRAMES as usize {
        let (left, right) = grids.split_at(PROBE_FRAMES as usize);
        effect(mean(left), mean(right))
    } else {
        (None, None)
    };
    Probe {
        support: verdict(codec, qp_delta),
        qp_delta,
        control_delta,
        feedback_grid: grids.first().map(|grid| (grid.width, grid.height)),
    }
}

fn mix(mut value: u32) -> u32 {
    value ^= value >> 16;
    value = value.wrapping_mul(0x7feb_352d);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846c_a68b);
    value ^ (value >> 16)
}

/// Grey 8x8 cells scrolling three pixels a frame. Fresh grain in squares of
/// `GRAIN` pixels gives both halves the same kind of residual on each frame.
/// Zero selects just the scrolling cells for the no-grain control.
pub fn probe_pixels<const GRAIN: u32>(width: u32, height: u32, frame: u32) -> Vec<u8> {
    let mut bytes = vec![0u8; width as usize * height as usize * 4];
    for (y, row) in bytes.chunks_exact_mut(width as usize * 4).enumerate() {
        let y = y as u32;
        for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = x as u32;
            let cell = mix(((x + 3 * frame) / 8) | ((y / 8) << 16)) % 160;
            let grain = std::num::NonZeroU32::new(GRAIN).map_or(0, |tile| {
                mix((x / tile) ^ ((y / tile) << 13) ^ (frame << 26) ^ 0x5bd1_e995) % 24
            });
            let level = (48 + cell + grain) as u8;
            *pixel = [level, level, level, 255];
        }
    }
    bytes
}
