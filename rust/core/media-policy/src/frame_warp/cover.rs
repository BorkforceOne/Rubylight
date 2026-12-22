//! Motion cover on the host (`rubylight_protocol::motion_cover`): one camera move for each
//! picture, for a client that lost the pictures after the one it holds.
//!
//! It measures on what Frame Warp already has, the captures' luma thumbnails and the shifts of
//! their nine cells ([`super::Motion`]), so it adds no GPU pass. [`step`] fits a homography to
//! the cells, refines it on the two thumbnails themselves (Gauss-Newton on the brightness, what
//! does not follow the camera weighed down) and keeps it only when it explains the change
//! clearly better than standing still does. [`CoverHost`] ties the moves, which are between
//! captures, to the video frames and writes the messages.

use std::collections::VecDeque;

use rubylight_protocol::motion_cover::{MAX_SKIP, MAX_STEPS, Move, Moves, Step};

use super::motion::{CellShift, GRID, Motion, Thumbnail, cell_spans};

/// Refinement passes at most. With more, no scene tried looked better (calculated on the tests'
/// scenes, with and without a figure in the middle).
const PASSES: usize = 3;
/// It stops once a pass changes no coefficient by more: about a twentieth of a thumbnail pixel.
const SETTLED: f64 = 2e-4;
/// A move has to leave less than this share of the change that standing still leaves.
const WORTH: f32 = 0.85;
/// Mean change per pixel, in luma codes, below which two thumbnails show the same.
const SAME: f32 = 0.35;
/// The difference from which on a pixel counts as something other than the camera, such as a
/// figure, an effect or what came into view. Fixed: a limit that tightens with the fit gives up
/// the near walls, which stand out most, and settles on the sky.
const OUTLIER: f32 = 40.0;
/// Every other pixel each way is enough to refine eight numbers.
const STRIDE: usize = 2;
/// Captures and frames remembered.
const REMEMBERED: usize = 16;

/// What Frame Warp found out about a pair of captures already.
#[derive(Clone, Copy, Debug, Default)]
pub struct Known<'a> {
    pub motion: Option<&'a Motion>,
    /// The picture cut to another scene between them.
    pub cut: bool,
    /// Thumbnail pixels that belong to the HUD.
    pub hud: Option<&'a [bool]>,
}

/// How the capture `cur` follows from `prev`, in fractions of the capture.
pub fn step(prev: &Thumbnail, cur: &Thumbnail, known: Known) -> Step {
    let (w, h) = (cur.width, cur.height);
    if (prev.width, prev.height) != (w, h) || prev.luma.len() != w * h || cur.luma.len() != w * h {
        return Step::Unknown;
    }
    if w < 4 * GRID || h < 4 * GRID {
        return Step::Unknown;
    }
    if known.cut {
        return Step::Cut;
    }
    let hud = known.hud.filter(|hud| hud.len() == w * h);
    let still = change(prev, cur, &Move::STILL, hud);
    // The same picture, or almost nothing of it left beside the HUD to tell.
    if still < SAME || still == f32::MAX {
        return Step::Still;
    }
    let from_cells = known.motion.map(|motion| fit_cells(motion, (w, h)));
    let start = match from_cells {
        Some(by) if change(prev, cur, &by, hud) < still => by,
        _ => Move::STILL,
    };
    let by = refine(&Smooth::of(prev), &Smooth::of(cur), start, hud);
    // The refined move may have run off, and then the cells' own is the better one.
    let best = [Some(by), from_cells]
        .into_iter()
        .flatten()
        .filter(Move::is_sane)
        .map(|by| (change(prev, cur, &by, hud), by))
        .min_by(|a, b| a.0.total_cmp(&b.0));
    match best {
        Some((left, by)) if left < WORTH * still => Step::Moved(by),
        _ => Step::Still,
    }
}

/// The thumbnail pixel's place from the picture's centre, in fractions of the picture.
fn place(at: usize, len: usize) -> f32 {
    (at as f32 + 0.5) / len as f32 - 0.5
}

/// The mean difference per pixel between `cur` and `prev` moved by `by`, outliers held to
/// [`OUTLIER`]; what `prev` does not show counts for nothing.
fn change(prev: &Thumbnail, cur: &Thumbnail, by: &Move, hud: Option<&[bool]>) -> f32 {
    let (w, h) = (cur.width, cur.height);
    let (mut sum, mut count) = (0.0f32, 0u32);
    for y in (0..h).step_by(STRIDE) {
        for x in (0..w).step_by(STRIDE) {
            if hud.is_some_and(|hud| hud[y * w + x]) {
                continue;
            }
            let from = by.apply([place(x, w), place(y, h)]);
            if let Some((value, _, _)) = sample(w, h, |i| f32::from(prev.luma[i]), from) {
                sum += (value - f32::from(cur.luma[y * w + x])).abs().min(OUTLIER);
                count += 1;
            }
        }
    }
    // A move that leaves less than a third of the picture in view explains nothing.
    if count as usize * 3 * STRIDE * STRIDE < w * h {
        return f32::MAX;
    }
    sum / count as f32
}

/// The value at the point `p` between four pixels and how it rises to the right and downward,
/// per picture width and height; `None` outside.
fn sample(w: usize, h: usize, luma: impl Fn(usize) -> f32, p: [f32; 2]) -> Option<(f32, f32, f32)> {
    let x = (p[0] + 0.5) * w as f32 - 0.5;
    let y = (p[1] + 0.5) * h as f32 - 0.5;
    let inside = x >= 0.0 && y >= 0.0 && x < (w - 1) as f32 && y < (h - 1) as f32;
    if !inside {
        return None;
    }
    let (left, top) = (x as usize, y as usize);
    let (fx, fy) = (x - left as f32, y - top as f32);
    let at = top * w + left;
    let (a, b, c, d) = (luma(at), luma(at + 1), luma(at + w), luma(at + w + 1));
    let (upper, lower) = (a + (b - a) * fx, c + (d - c) * fx);
    let right = (b - a) * (1.0 - fy) + (d - c) * fy;
    Some((
        upper + (lower - upper) * fy,
        right * w as f32,
        (lower - upper) * h as f32,
    ))
}

/// A thumbnail smoothed by one pixel each way, so that its slopes hold a little farther.
struct Smooth {
    width: usize,
    height: usize,
    luma: Vec<f32>,
}

impl Smooth {
    fn of(thumbnail: &Thumbnail) -> Self {
        let (w, h) = (thumbnail.width, thumbnail.height);
        let source = &thumbnail.luma;
        let mut rows = vec![0.0f32; w * h];
        for (out, row) in rows.chunks_exact_mut(w).zip(source.chunks_exact(w)) {
            for x in 0..w {
                let (left, right) = (row[x.saturating_sub(1)], row[(x + 1).min(w - 1)]);
                out[x] = f32::from(u16::from(left) + 2 * u16::from(row[x]) + u16::from(right));
            }
        }
        let mut luma = vec![0.0f32; w * h];
        for y in 0..h {
            let (above, below) = (y.saturating_sub(1) * w, (y + 1).min(h - 1) * w);
            for x in 0..w {
                luma[y * w + x] =
                    (rows[above + x] + 2.0 * rows[y * w + x] + rows[below + x]) / 16.0;
            }
        }
        Self {
            width: w,
            height: h,
            luma,
        }
    }
}

/// The normal equations of a least-squares fit of a small move.
struct Normal {
    a: [[f64; 8]; 8],
    b: [f64; 8],
}

impl Normal {
    fn new() -> Self {
        Self {
            a: [[0.0; 8]; 8],
            b: [0.0; 8],
        }
    }

    fn add(&mut self, row: [f32; 8], value: f32, weight: f32) {
        for (i, coefficient) in row.iter().enumerate() {
            let left = f64::from(coefficient * weight);
            for (cell, right) in self.a[i][i..].iter_mut().zip(&row[i..]) {
                *cell += left * f64::from(*right);
            }
            self.b[i] += left * f64::from(value);
        }
    }

    /// The solution, held toward zero by `hold` (a share of the equations' own size): the
    /// perspective terms four times as much, since they are the ones a flat picture leaves open.
    fn solve(mut self, hold: f64) -> Option<[f64; 8]> {
        for i in 1..8 {
            for j in 0..i {
                self.a[i][j] = self.a[j][i];
            }
        }
        let size: f64 = (0..8).map(|i| self.a[i][i]).sum();
        if !(size.is_finite() && size > 0.0) {
            return None;
        }
        for (i, share) in [1.0, 1.0, 0.0, 1.0, 1.0, 0.0, 4.0, 4.0]
            .into_iter()
            .enumerate()
        {
            self.a[i][i] += (hold * share + 1e-9) * size;
        }
        for i in 0..8 {
            let pivot =
                (i..8).max_by(|&p, &q| self.a[p][i].abs().total_cmp(&self.a[q][i].abs()))?;
            self.a.swap(i, pivot);
            self.b.swap(i, pivot);
            let (head, tail) = self.a.split_at_mut(i + 1);
            let row = &head[i];
            if row[i].abs() < 1e-12 * size {
                return None;
            }
            for (below, line) in tail.iter_mut().enumerate() {
                let share = line[i] / row[i];
                for (value, above) in line[i..].iter_mut().zip(&row[i..]) {
                    *value -= share * above;
                }
                self.b[i + 1 + below] -= share * self.b[i];
            }
        }
        for i in (0..8).rev() {
            let known: f64 = (i + 1..8).map(|j| self.a[i][j] * self.b[j]).sum();
            self.b[i] = (self.b[i] - known) / self.a[i][i];
        }
        self.b.iter().all(|v| v.is_finite()).then_some(self.b)
    }
}

/// The move `STILL` changed by the small amounts `by`.
fn small(by: [f64; 8]) -> Move {
    let mut out = Move::STILL;
    for (value, by) in out.0.iter_mut().zip(by) {
        *value += by as f32;
    }
    out
}

/// The move through the cells' shifts, those far from it weighed down.
fn fit_cells(motion: &Motion, size: (usize, usize)) -> Move {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let (columns, rows) = (cell_spans(size.0), cell_spans(size.1));
    let centre = |(from, to): (usize, usize), len: f32| (from + to) as f32 * 0.5 / len - 0.5;
    // Where each of a cell's two shifts was measured and how far back the picture lay there.
    let shifts: Vec<([f32; 2], [f32; 2], [f32; 2])> = motion
        .cells
        .iter()
        .enumerate()
        .filter_map(|(at, cell)| {
            let CellShift { dx, dy, place, .. } = (*cell)?;
            let middle = [centre(columns[at % GRID], w), centre(rows[at / GRID], h)];
            let (across, down) = match place {
                Some([x, y]) => ([x.along / w, x.across / h], [y.across / w, y.along / h]),
                None => (middle, middle),
            };
            Some((across, down, [-dx / w, -dy / h]))
        })
        .collect();
    let flat = small([
        0.0,
        0.0,
        f64::from(-motion.dx / w),
        0.0,
        0.0,
        f64::from(-motion.dy / h),
        0.0,
        0.0,
    ]);
    if shifts.len() < 4 {
        return flat;
    }
    let mut by = flat;
    for _ in 0..6 {
        let mut normal = Normal::new();
        for &(across, down, back) in &shifts {
            let off = [
                (by.apply(across)[0] - across[0] - back[0]) * w,
                (by.apply(down)[1] - down[1] - back[1]) * h,
            ];
            // Half weight at one and a half thumbnail pixels off.
            let weight = 1.0 / (1.0 + (off[0] * off[0] + off[1] * off[1]) / 2.25);
            let [x, y] = across;
            let to = x + back[0];
            normal.add(
                [x, y, 1.0, 0.0, 0.0, 0.0, -to * x, -to * y],
                back[0],
                weight,
            );
            let [x, y] = down;
            let to = y + back[1];
            normal.add(
                [0.0, 0.0, 0.0, x, y, 1.0, -to * x, -to * y],
                back[1],
                weight,
            );
        }
        match normal.solve(2e-3).map(small) {
            Some(next) if next.is_sane() => by = next,
            _ => return flat,
        }
    }
    by
}

/// `start` refined until `prev` moved by it looks like `cur`.
fn refine(prev: &Smooth, cur: &Smooth, start: Move, hud: Option<&[bool]>) -> Move {
    let (w, h) = (cur.width, cur.height);
    let mut by = start;
    for _ in 0..PASSES {
        let mut normal = Normal::new();
        for y in (0..h).step_by(STRIDE) {
            let py = place(y, h);
            for x in (0..w).step_by(STRIDE) {
                let at = y * w + x;
                if hud.is_some_and(|hud| hud[at]) {
                    continue;
                }
                let px = place(x, w);
                // The slopes are taken where the point lies in `prev`: right for the small
                // zoom and turn between two pictures.
                let Some((value, gx, gy)) = sample(w, h, |i| prev.luma[i], by.apply([px, py]))
                else {
                    continue;
                };
                let left = cur.luma[at] - value;
                let far = left / OUTLIER;
                let along = gx * px + gy * py;
                normal.add(
                    [
                        gx * px,
                        gx * py,
                        gx,
                        gy * px,
                        gy * py,
                        gy,
                        -along * px,
                        -along * py,
                    ],
                    left,
                    1.0 / (1.0 + far * far),
                );
            }
        }
        let Some(change) = normal.solve(2e-5) else {
            break;
        };
        // The change is on the current picture's side: a point moves by it first.
        let Some(next) = small(change).then(&by) else {
            break;
        };
        by = next;
        if change.iter().all(|value| value.abs() < SETTLED) {
            break;
        }
    }
    by
}

/// A capture's move as a move of the stream's picture, in which the capture sits at `content`
/// (x, y, width, height) with black bars around it.
fn on_picture(by: &Move, picture: (u16, u16), content: (u16, u16, u16, u16)) -> Option<Move> {
    let (pw, ph) = (f32::from(picture.0), f32::from(picture.1));
    let [x, y, w, h] = [content.0, content.1, content.2, content.3].map(f32::from);
    if w < 1.0 || h < 1.0 || pw < 1.0 || ph < 1.0 {
        return None;
    }
    if (x, y, w, h) == (0.0, 0.0, pw, ph) {
        return Some(*by);
    }
    // A point of the picture lies at `scale * p + shift` in fractions of the capture; the move
    // goes there, happens and comes back.
    let (sx, tx) = (pw / w, (0.5 * pw - x) / w - 0.5);
    let (sy, ty) = (ph / h, (0.5 * ph - y) / h - 0.5);
    let [a, b, c, d, e, f, g, k] = by.0;
    let columns = |p: [f32; 3]| [p[0] * sx, p[1] * sy, p[0] * tx + p[1] * ty + p[2]];
    let (first, second, third) = (columns([a, b, c]), columns([d, e, f]), columns([g, k, 1.0]));
    let mut out = [0.0f32; 8];
    for j in 0..3 {
        out[j] = (first[j] - tx * third[j]) / sx;
        out[3 + j] = (second[j] - ty * third[j]) / sy;
        if j < 2 {
            out[6 + j] = third[j];
        }
    }
    let scale = third[2];
    if scale.is_nan() || scale < 0.25 {
        return None;
    }
    Some(Move(out.map(|value| value / scale))).filter(Move::is_sane)
}

/// Which move leads to which video frame, and the messages about it.
#[derive(Clone, Debug, Default)]
pub struct CoverHost {
    /// Steps between captures: the times of the two and how the later follows.
    steps: VecDeque<(u64, u64, Step)>,
    /// The last frames tagged and the capture time of the picture each shows.
    frames: VecDeque<(u32, u64)>,
}

impl CoverHost {
    /// The step from the capture at `t0_us` to the one at `t1_us`, in fractions of a capture
    /// that sits at `content` in the stream's `picture`.
    pub fn on_step(
        &mut self,
        (t0_us, t1_us): (u64, u64),
        step: Step,
        picture: (u16, u16),
        content: (u16, u16, u16, u16),
    ) {
        if t1_us <= t0_us {
            return;
        }
        let step = match step {
            Step::Moved(by) => on_picture(&by, picture, content).map_or(Step::Unknown, Step::Moved),
            other => other,
        };
        self.steps.push_back((t0_us, t1_us, step));
        while self.steps.len() > REMEMBERED {
            self.steps.pop_front();
        }
    }

    /// Frame `frame` goes out showing the capture of `capture_us`: the message with the moves
    /// up to the newest picture measured. `None` while there is nothing to say.
    pub fn on_frame(&mut self, frame: u32, capture_us: u64) -> Option<Vec<u8>> {
        // A number again, or an older one, is a stream that started over.
        if self.frames.back().is_some_and(|&(last, _)| frame <= last) {
            self.frames.clear();
        }
        self.frames.push_back((frame, capture_us));
        while self.frames.len() > REMEMBERED {
            self.frames.pop_front();
        }
        let steps: Vec<Step> = (0..self.frames.len().saturating_sub(1))
            .map(|back| self.step_to(self.frames.len() - 1 - back))
            .collect();
        let skip = steps.iter().position(|step| *step != Step::Unknown)?;
        let moves = Moves {
            frame,
            skip: u8::try_from(skip).ok().filter(|skip| *skip <= MAX_SKIP)?,
            steps: steps.into_iter().skip(skip).take(MAX_STEPS).collect(),
        };
        moves.encode()
    }

    /// How the frame at `index` of `frames` follows from the one before it.
    fn step_to(&self, index: usize) -> Step {
        let ((before, from), (frame, to)) = (self.frames[index - 1], self.frames[index]);
        if frame != before.wrapping_add(1) {
            return Step::Unknown;
        }
        if to <= from {
            return Step::Still;
        }
        // The measured steps over that time, newest first: several for a frame that skipped
        // captures, a share of one after a capture nobody measured.
        let mut open = to;
        let mut whole: Option<Move> = None;
        for &(t0, t1, step) in self.steps.iter().rev() {
            if t1 < open || t0 >= open {
                continue;
            }
            let start = t0.max(from);
            match step {
                Step::Moved(by) => {
                    let by = by.scaled((open - start) as f32 / (t1 - t0) as f32);
                    whole = match whole {
                        Some(newer) => newer.then(&by),
                        None => Some(by),
                    };
                    if whole.is_none() {
                        return Step::Unknown;
                    }
                }
                Step::Still => {}
                Step::Unknown | Step::Cut => return step,
            }
            open = start;
            if open == from {
                return whole.map_or(Step::Still, Step::Moved);
            }
        }
        Step::Unknown
    }
}

#[cfg(test)]
mod tests;
