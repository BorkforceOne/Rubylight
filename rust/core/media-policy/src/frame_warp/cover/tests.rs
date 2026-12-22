//! Motion cover on pictures whose camera is known: a street of textured walls, a floor and a sky
//! seen through a 90 degree lens, with a figure that walks and a HUD that stays. Each check runs
//! what the host does, thumbnails and Frame Warp's measurement first, and reads the messages back
//! as a client.

use super::*;
use crate::frame_warp::{Measurer, Resets, THUMBNAIL_WIDTH};

const WIDTH: usize = 512;
const HEIGHT: usize = 288;
const PICTURE: (u16, u16) = (WIDTH as u16, HEIGHT as u16);
const FULL: (u16, u16, u16, u16) = (0, 0, PICTURE.0, PICTURE.1);
const FRAME_US: u64 = 16_667;

/// Smooth noise with detail down to about a pixel, 0 to 1.
fn texture(u: f32, v: f32, seed: u32) -> f32 {
    let corner = |x: i32, y: i32| {
        let mut n = (x as u32).wrapping_mul(0x9E37_79B1)
            ^ (y as u32).wrapping_mul(0x85EB_CA77)
            ^ seed.wrapping_mul(0xC2B2_AE3D);
        n = (n ^ (n >> 15)).wrapping_mul(0x2C1B_3C6D);
        ((n ^ (n >> 13)) & 0xFFFF) as f32 / 65_535.0
    };
    let mut sum = 0.0;
    let (mut scale, mut share) = (1.0, 0.5);
    for _ in 0..4 {
        let (x, y) = (u * scale, v * scale);
        let (left, top) = (x.floor(), y.floor());
        let (fx, fy) = (x - left, y - top);
        let (left, top) = (left as i32, top as i32);
        let upper = corner(left, top) * (1.0 - fx) + corner(left + 1, top) * fx;
        let lower = corner(left, top + 1) * (1.0 - fx) + corner(left + 1, top + 1) * fx;
        sum += share * (upper * (1.0 - fy) + lower * fy);
        scale *= 2.7;
        share *= 0.6;
    }
    sum / 1.088
}

#[derive(Clone, Copy)]
enum Walk {
    /// Turning at up to 113 degrees a second.
    Turn,
    /// Strafing with the eyes ahead, at 4.7 metres a second at frame 30.
    Strafe,
    /// Running down the street.
    Run,
}

/// Yaw, and where the camera stands: across and ahead.
fn camera(walk: Walk, frame: u32) -> (f32, f32, f32) {
    let t = frame as f32 / 60.0;
    match walk {
        Walk::Turn => (0.9 * (2.2 * t).sin(), 0.0, 2.0 * t),
        Walk::Strafe => (0.15 * (4.0 * t).sin(), 1.8 * (2.6 * t - 1.3).sin(), t),
        Walk::Run => (0.05 * (3.0 * t).sin(), 0.0, 6.0 * t),
    }
}

/// The picture at `frame`, luma.
fn render(walk: Walk, frame: u32) -> Vec<u8> {
    let (yaw, across, ahead) = camera(walk, frame);
    let (sin, cos) = yaw.sin_cos();
    let mut out = Vec::with_capacity(WIDTH * HEIGHT);
    for row in 0..HEIGHT {
        let y = (row as f32 + 0.5 - HEIGHT as f32 / 2.0) / (WIDTH as f32 / 2.0);
        for column in 0..WIDTH {
            let x = (column as f32 + 0.5) / (WIDTH as f32 / 2.0) - 1.0;
            let (dx, dz) = (x * cos + sin, cos - x * sin);
            // The sky, then whatever is nearest.
            let mut luma = 90.0 + 120.0 * texture(dx.atan2(dz) * 9.0, y * 9.0, 1);
            let mut nearest = f32::INFINITY;
            if y > 0.0 {
                nearest = 1.7 / y;
                let (u, v) = (across + nearest * dx, ahead + nearest * dz);
                luma = 30.0 + 150.0 * texture(u * 2.0, v * 2.0, 2);
            }
            for side in [-4.0f32, 4.0] {
                let far = (side - across) / dx;
                let up = far * y;
                if far > 0.05 && far < nearest && up > -3.2 {
                    nearest = far;
                    luma = 20.0 + 200.0 * texture((ahead + far * dz) * 1.5, up * 1.5, 3);
                }
            }
            let far = 9.0 / dz.max(1e-3);
            let step = across + far * dx - 0.04 * frame as f32;
            if far < nearest && step.abs() < 0.4 && far * y > -0.2 {
                luma = 230.0 * texture(step * 6.0, far * y * 6.0, 4);
            }
            if (20..110).contains(&column) && (HEIGHT - 30..HEIGHT - 14).contains(&row) {
                luma = if column < 80 { 210.0 } else { 40.0 };
            }
            out.push(luma.clamp(0.0, 255.0) as u8);
        }
    }
    out
}

/// The picture as the GPU makes a thumbnail of it.
fn thumbnail(picture: &[u8], frame: u32) -> Thumbnail {
    let scale = WIDTH / THUMBNAIL_WIDTH;
    let (width, height) = (WIDTH / scale, HEIGHT / scale);
    let luma = (0..width * height)
        .map(|at| {
            let (x, y) = (at % width * scale, at / width * scale);
            let sum: u32 = (0..scale * scale)
                .map(|i| u32::from(picture[(y + i / scale) * WIDTH + x + i % scale]))
                .sum();
            (sum / (scale * scale) as u32) as u8
        })
        .collect();
    Thumbnail {
        width,
        height,
        luma,
        at_us: u64::from(frame) * FRAME_US,
    }
}

/// `held` drawn where `by` says its points went.
fn moved(held: &[u8], by: &Move) -> Vec<u8> {
    (0..WIDTH * HEIGHT)
        .map(|at| {
            let from = by.apply([place(at % WIDTH, WIDTH), place(at / WIDTH, HEIGHT)]);
            let x = ((from[0] + 0.5) * WIDTH as f32 - 0.5).clamp(0.0, (WIDTH - 1) as f32);
            let y = ((from[1] + 0.5) * HEIGHT as f32 - 0.5).clamp(0.0, (HEIGHT - 1) as f32);
            let (left, top) = (x as usize, y as usize);
            let (right, below) = ((left + 1).min(WIDTH - 1), (top + 1).min(HEIGHT - 1));
            let (fx, fy) = (x - left as f32, y - top as f32);
            let at = |x: usize, y: usize| f32::from(held[y * WIDTH + x]);
            let upper = at(left, top) * (1.0 - fx) + at(right, top) * fx;
            let lower = at(left, below) * (1.0 - fx) + at(right, below) * fx;
            (upper * (1.0 - fy) + lower * fy) as u8
        })
        .collect()
}

/// How far two pictures are apart, in dB of PSNR.
fn likeness(a: &[u8], b: &[u8]) -> f32 {
    let sum: f64 = a
        .iter()
        .zip(b)
        .map(|(a, b)| (f64::from(*a) - f64::from(*b)).powi(2))
        .sum();
    (10.0 * (65_025.0 * a.len() as f64 / sum.max(1.0)).log10()) as f32
}

/// The messages the host sends over `frames`, each frame measured after the next one's tag, as
/// it happens in a stream.
fn messages(walk: Walk, frames: std::ops::Range<u32>) -> Vec<Moves> {
    let mut measurer = Measurer::default();
    let mut host = CoverHost::default();
    let mut out = Vec::new();
    for frame in frames {
        out.extend(host.on_frame(frame, u64::from(frame) * FRAME_US));
        let thumbnail = thumbnail(&render(walk, frame), frame);
        let measured = measurer.measure(&thumbnail);
        if let Some((from, step)) = measurer.cover_step(&thumbnail, &measured) {
            host.on_step((from, thumbnail.at_us), step, PICTURE, FULL);
        }
        measurer.keep(thumbnail, true, Resets::default());
    }
    out.iter()
        .map(|wire| Moves::decode(wire).unwrap())
        .collect()
}

/// The move from picture `to` back to `from`, out of one message.
fn compose(moves: &Moves, from: u32, to: u32) -> Option<Move> {
    let newest = moves.frame - u32::from(moves.skip);
    let mut whole = Move::STILL;
    for frame in (from + 1..=to).rev() {
        match moves.steps.get(newest.checked_sub(frame)? as usize)? {
            Step::Moved(by) => whole = whole.then(by)?,
            Step::Still => {}
            Step::Unknown | Step::Cut => return None,
        }
    }
    Some(whole)
}

/// What the feature is for: after one, two and four lost pictures the held one, moved, is far
/// closer to the true picture than standing still.
#[test]
fn a_moved_picture_is_closer_to_the_truth_than_a_still_one() {
    // The gain in dB asked for after 1, 2 and 4 pictures, about 30 % under what the fit
    // reaches. Walls slide past each other in a strafe, which one move cannot follow.
    for (name, walk, wanted) in [
        ("turn", Walk::Turn, [4.0, 3.2, 2.4]),
        ("strafe", Walk::Strafe, [1.0, 1.1, 1.3]),
        ("run", Walk::Run, [2.1, 2.0, 1.6]),
    ] {
        let last = messages(walk, 20..32).pop().unwrap();
        assert_eq!((last.frame, last.skip), (31, 1), "{name}");
        let truth = render(walk, 30);
        for (lost, wanted) in [1u32, 2, 4].into_iter().zip(wanted) {
            let held = render(walk, 30 - lost);
            let by = compose(&last, 30 - lost, 30).expect("every step measured");
            let still = likeness(&held, &truth);
            let covered = likeness(&moved(&held, &by), &truth);
            println!("{name} {lost} lost: still {still:.1} dB, moved {covered:.1} dB");
            assert!(
                covered >= still + wanted,
                "{name}, {lost} lost: {still} to {covered}"
            );
        }
    }
}

#[test]
fn a_still_picture_a_cut_and_a_strange_size_say_so() {
    let picture = render(Walk::Turn, 5);
    let (a, b) = (thumbnail(&picture, 1), thumbnail(&picture, 2));
    assert_eq!(step(&a, &b, Known::default()), Step::Still);
    let cut = Known {
        cut: true,
        ..Known::default()
    };
    assert_eq!(step(&a, &b, cut), Step::Cut);
    let mut other = b.clone();
    other.height -= 1;
    other.luma.truncate(other.width * other.height);
    assert_eq!(step(&a, &other, Known::default()), Step::Unknown);
    // Two unrelated pictures without a word about a cut: no move explains them.
    let strange = thumbnail(&render(Walk::Run, 400), 2);
    let found = step(&a, &strange, Known::default());
    if let Step::Moved(by) = found {
        assert!(change(&a, &strange, &by, None) < change(&a, &strange, &Move::STILL, None));
    }
}

#[test]
fn a_letterboxed_capture_moves_inside_its_bars() {
    // A 4:3 capture in a 16:9 picture: 384 of 512 columns.
    let content = (64, 0, 384, 288);
    let by = Move([1.01, 0.002, 0.03, -0.001, 0.99, 0.02, 0.05, -0.03]);
    let whole = on_picture(&by, PICTURE, content).unwrap();
    for p in [[0.0f32, 0.0], [0.3, -0.4], [-0.25, 0.5]] {
        // The same point, once on the capture and once on the picture.
        let on = |p: [f32; 2]| [p[0] * 384.0 / 512.0, p[1]];
        let (a, b) = (on(by.apply(p)), whole.apply(on(p)));
        assert!(
            (a[0] - b[0]).abs() < 1e-5 && (a[1] - b[1]).abs() < 1e-5,
            "{a:?} {b:?}"
        );
    }
    assert_eq!(on_picture(&by, PICTURE, FULL), Some(by));
    assert_eq!(on_picture(&by, PICTURE, (0, 0, 0, 0)), None);
}

fn shift(by: f32) -> Move {
    Move([1.0, 0.0, by, 0.0, 1.0, 0.0, 0.0, 0.0])
}

#[test]
fn frames_get_the_moves_between_the_captures_they_show() {
    let mut host = CoverHost::default();
    let at = |capture: u64| capture * FRAME_US;
    assert_eq!(host.on_frame(1, at(1)), None);
    assert_eq!(host.on_frame(2, at(2)), None, "nothing measured yet");
    host.on_step((at(1), at(2)), Step::Moved(shift(0.02)), PICTURE, FULL);
    // Frame 3 repeats the picture; the capture of frame 4 was not measured, the next one was,
    // over both.
    host.on_frame(3, at(2));
    host.on_frame(4, at(3));
    host.on_step((at(2), at(4)), Step::Moved(shift(0.03)), PICTURE, FULL);
    host.on_frame(5, at(4));
    host.on_step((at(4), at(5)), Step::Cut, PICTURE, FULL);
    host.on_frame(6, at(5));
    let moves = Moves::decode(&host.on_frame(7, at(6)).unwrap()).unwrap();
    assert_eq!((moves.frame, moves.skip), (7, 1));
    let shifts: Vec<Option<f32>> = moves
        .steps
        .iter()
        .map(|step| match step {
            Step::Moved(by) => Some(by.0[2]),
            Step::Still => Some(0.0),
            Step::Unknown | Step::Cut => None,
        })
        .collect();
    assert_eq!(moves.steps[0], Step::Cut);
    let wanted = [None, Some(0.015), Some(0.015), Some(0.0), Some(0.02)];
    for (found, wanted) in shifts.iter().zip(wanted) {
        assert_eq!(found.is_some(), wanted.is_some(), "{shifts:?}");
        assert!(
            (found.unwrap_or(0.0) - wanted.unwrap_or(0.0)).abs() < 1e-4,
            "{shifts:?}"
        );
    }

    // A frame that skipped a capture moves by both steps.
    host.on_step((at(5), at(6)), Step::Moved(shift(0.01)), PICTURE, FULL);
    host.on_step((at(6), at(7)), Step::Moved(shift(0.02)), PICTURE, FULL);
    host.on_frame(8, at(7));
    host.on_frame(9, at(7));
    let mut skipped = CoverHost::default();
    skipped.on_step((at(5), at(6)), Step::Moved(shift(0.01)), PICTURE, FULL);
    skipped.on_step((at(6), at(7)), Step::Moved(shift(0.02)), PICTURE, FULL);
    skipped.on_frame(1, at(5));
    let moves = Moves::decode(&skipped.on_frame(2, at(7)).unwrap()).unwrap();
    assert_eq!((moves.skip, moves.steps.len()), (0, 1));
    assert!(matches!(moves.steps[0], Step::Moved(by) if (by.0[2] - 0.03).abs() < 1e-4));

    // A gap in the numbers is a frame nobody was told about, and a lower number a new stream.
    host.on_frame(11, at(8));
    host.on_step((at(7), at(8)), Step::Moved(shift(0.25)), PICTURE, FULL);
    let moves = Moves::decode(&host.on_frame(12, at(9)).unwrap()).unwrap();
    assert!(!moves.steps.contains(&Step::Moved(shift(0.25))));
    assert_eq!(host.on_frame(1, at(10)), None);
}
