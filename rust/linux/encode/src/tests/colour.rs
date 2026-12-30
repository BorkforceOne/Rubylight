//! Synthetic pictures through the Vulkan converter, including on lavapipe.
use super::{converted, converted_with, ffi, target};

const WIDTH: usize = 32;
const SIZE: usize = WIDTH * 16;

/// A PQ desktop into the given BT.2020 transfer. Read the ten-bit codes from P010.
fn from_pq(buffer: bool, transfer: i32, pixels: &[[u8; 3]], width: usize) -> Option<Vec<u16>> {
    let view = ffi::View {
        source_pq: 1,
        white_nits: 203.,
        ..Default::default()
    };
    ten_bit(buffer, transfer, pixels, width, view)
}

fn ten_bit(
    buffer: bool,
    transfer: i32,
    pixels: &[[u8; 3]],
    width: usize,
    view: ffi::View,
) -> Option<Vec<u16>> {
    let raw = ffi::Settings {
        ten_bit: 1,
        matrix: 9,
        transfer,
        ..target(WIDTH, SIZE / WIDTH, buffer)
    };
    let out = converted_with(&raw, pixels, width, view, 1)?;
    Some(
        out.as_chunks::<2>()
            .0
            .iter()
            .map(|&p| u16::from_le_bytes(p) >> 6)
            .collect(),
    )
}

#[test]
fn hlg_and_wide_sdr_limit_highlights_before_chroma() {
    // PQ 230/255 and 130/255 approximate 4000 and 100 nits. At the output
    // red and green clip to white while the blue channel stays below it.
    for buffer in [false, true] {
        for (transfer, blue) in [(18, 0.49), (14, 0.706)] {
            let Some(out) = from_pq(buffer, transfer, &[[230, 230, 130]; SIZE], WIDTH) else {
                return;
            };
            let y = (f64::from(out[0]) - 64.) / 876.;
            let cb = (f64::from(out[SIZE]) - 512.) / 896.;
            let b = y + 2. * (1. - 0.0593) * cb;
            assert!(
                y <= 1. && (b - blue).abs() < 0.01,
                "transfer {transfer}, Y {y}, B {b}"
            );
        }
    }
}

#[test]
fn pyrowave_centres_chroma_and_standard_codecs_keep_left_siting() {
    let mut edge = [[0; 3]; SIZE];
    for row in edge.as_chunks_mut::<WIDTH>().0 {
        row[8..].fill([255, 0, 0]);
    }
    for slices in [0, 2, 3] {
        let mut raw = target(WIDTH, SIZE / WIDTH, false);
        raw.slices = slices;
        let Some(out) = converted(&raw, &edge, WIDTH, 1) else {
            return;
        };
        // At column 8 the centred block is all red. The left-sited filter
        // still sees the preceding black pixel with a quarter of the weight.
        if slices == 3 {
            assert_eq!(out[SIZE + SIZE / 4 + 4], 240);
        } else {
            // Check every byte of the native SDR picture against the original BT.709 codes.
            for row in out[..SIZE].as_chunks::<WIDTH>().0 {
                assert_eq!(&row[..8], &[16; 8]);
                assert_eq!(&row[8..], &[63; WIDTH - 8]);
            }
            for row in out[SIZE..SIZE * 3 / 2].as_chunks::<WIDTH>().0 {
                assert_eq!(&row[..8], &[128; 8]);
                assert_eq!(&row[8..10], &[109, 212]);
                assert_eq!(&row[10..], &[102, 240].repeat((WIDTH - 10) / 2));
            }
        }
    }
}

#[test]
fn pq_downscale_averages_light_before_encoding_luma() {
    // Halving both dimensions covers two near-1000 nit whites and two blacks.
    // Reducing by 3:2 covers one whole white and half a black in every column.
    for (width, period, expected) in [(WIDTH * 2, 2, 500.), (WIDTH * 3 / 2, 3, 675.)] {
        let stripes: Vec<_> = (0..width * width / 2)
            .map(|i| [if i % period == 1 { 0 } else { 192 }; 3])
            .collect();
        for buffer in [false, true] {
            let Some(out) = from_pq(buffer, 16, &stripes, width) else {
                return;
            };
            for &code in &out[..SIZE] {
                let pq = (f64::from(code) - 64.) / 876.;
                let q = pq.powf(1. / 78.84375);
                let nits = 10000.
                    * ((q - 0.8359375).max(0.) / (18.8515625 - 18.6875 * q))
                        .powf(1. / 0.1593017578125);
                assert!(
                    (nits - expected).abs() < 15.,
                    "width {width}, code {code}, {nits} nits"
                );
            }
        }
    }
}

#[test]
fn hdr_text_chroma_averages_the_three_columns_in_light() {
    // Black, red, white at about 203 nits. The left-sited filter sees
    // three quarters red light and a quarter each of green and blue.
    let mut edge = [[0; 3]; SIZE];
    for row in edge.as_chunks_mut::<WIDTH>().0 {
        row[8] = [148, 0, 0];
        row[9..].fill([148; 3]);
    }
    for buffer in [false, true] {
        for (transfer, cb, cr) in [(16, 498, 561), (18, 482, 620)] {
            let Some(out) = from_pq(buffer, transfer, &edge, WIDTH) else {
                return;
            };
            let pair = &out[SIZE + 8..][..2];
            assert!(
                pair[0].abs_diff(cb) <= 1 && pair[1].abs_diff(cr) <= 1,
                "transfer {transfer}, {pair:?}"
            );
        }
    }
}

#[test]
fn pq_highlights_are_reduced_before_sdr_tone_mapping() {
    // Two pixels at PQ 192/255 and two black give 505 nits. BT.2446
    // Method B at a 1000-nit peak maps this grey to limited-range Y 224.
    let stripes = [[192; 3], [0; 3]].repeat(SIZE * 2);
    for buffer in [false, true] {
        let view = ffi::View {
            source_pq: 1,
            tone_map_peak: 1000,
            ..Default::default()
        };
        let raw = target(WIDTH, SIZE / WIDTH, buffer);
        let Some(out) = converted_with(&raw, &stripes, WIDTH * 2, view, 1) else {
            return;
        };
        for &y in &out[..SIZE] {
            assert!(y.abs_diff(224) <= 1, "Y {y}");
        }
        assert_eq!(&out[SIZE..SIZE * 3 / 2], &[128; SIZE / 2]);
    }
}

#[test]
fn sdr_white_and_black_in_an_hdr_stream_give_half_the_reference_white() {
    let stripes = [[255; 3], [0; 3]].repeat(SIZE * 2);
    for buffer in [false, true] {
        let view = ffi::View {
            white_nits: 203.,
            ..Default::default()
        };
        let Some(out) = ten_bit(buffer, 16, &stripes, WIDTH * 2, view) else {
            return;
        };
        // 101.5 nits in limited-range ten-bit PQ.
        for &code in &out[..SIZE] {
            assert!(code.abs_diff(510) <= 1, "Y {code}");
        }
    }
}

#[test]
fn reduced_pq_keeps_the_panel_and_pointer_in_their_own_colour_spaces() {
    // Red PQ stripes at 202 nits and black. The pointer covers the first
    // four output columns in half-transparent sRGB blue. The panel is opaque
    // sRGB green. Values below are limited-range PQ Y, Cb, Cr for BT.2020.
    let menu = [0u8, 255, 0, 255].repeat(8 * 4);
    for (period, desktop, pointer) in [
        (2, [181, 448, 740], [287, 628, 630]),
        (3, [188, 445, 753], [293, 625, 642]),
    ] {
        let width = if period == 2 {
            WIDTH * 2
        } else {
            WIDTH * 3 / 2
        };
        let pixels: Vec<_> = (0..width * width / 2)
            .map(|i| [if i % period == 1 { 0 } else { 148 }, 0, 0])
            .collect();
        let size = 4 * width / WIDTH;
        let cursor = [0u8, 0, 255, 128].repeat(size * size);
        for buffer in [false, true] {
            let view = ffi::View {
                source_pq: 1,
                white_nits: 203.,
                cursor: ffi::Layer {
                    rgba: cursor.as_ptr(),
                    at: [0, 0],
                    size: [size as u32; 2],
                },
                menu: ffi::Layer {
                    rgba: menu.as_ptr(),
                    at: [8, 0],
                    size: [8, 4],
                },
                ..Default::default()
            };
            let Some(out) = ten_bit(buffer, 16, &pixels, width, view) else {
                return;
            };
            for (x, expected) in [(2, pointer), (10, [529, 424, 474]), (20, desktop)] {
                let actual = [out[x], out[SIZE + x], out[SIZE + x + 1]];
                for (a, e) in actual.into_iter().zip(expected) {
                    assert!(a.abs_diff(e) <= 1, "{width} {buffer} x{x}: {actual:?}");
                }
            }
        }
    }
}

#[test]
fn pq_four_to_three_reduction_keeps_each_columns_share_of_light() {
    // At 4:3 each output column gets 3:1, 2:2 then 1:3. A white,
    // black, white, black sequence gives 758, 505 then 253 nits.
    let stripes = [[192; 3], [0; 3]].repeat(SIZE / 2);
    for buffer in [false, true] {
        let raw = ffi::Settings {
            ten_bit: 1,
            matrix: 9,
            transfer: 16,
            ..target(24, 12, buffer)
        };
        let view = ffi::View {
            source_pq: 1,
            ..Default::default()
        };
        let Some(out) = converted_with(&raw, &stripes, WIDTH, view, 1) else {
            return;
        };
        for (i, &pixel) in out[..24 * 12 * 2].as_chunks::<2>().0.iter().enumerate() {
            let code = u16::from_le_bytes(pixel) >> 6;
            assert!(
                code.abs_diff([696, 658, 593][i % 3]) <= 1,
                "pixel {i}, Y {code}"
            );
        }
    }
}

#[test]
fn pyrowave_worker_builds_every_scale_before_ready() {
    unsafe extern "C" {
        fn rl_test_worker_prime(hdr: i32) -> i32;
    }
    for hdr in [0, 1] {
        // SAFETY: the fixture owns its Vulkan device and all test pictures.
        match unsafe { rl_test_worker_prime(hdr) } {
            0 => (),
            1 => eprintln!("SKIPPED: no Vulkan device, even on the CPU"),
            _ => panic!("worker left shaders to build after ready, HDR {hdr}"),
        }
    }
}

#[test]
fn pyrowave_keeps_the_fast_area_filter_at_fractional_sizes() {
    // At 2:1, PyroWave still averages in light. At 3:2 and 4:3, the
    // sampler averages the PQ codes before the centred chroma filter.
    for (width, height, period, expected) in [
        (16, 8, 2, [658; 3]),
        (32, 16, 3, [504; 3]),
        (24, 12, 2, [559, 393, 228]),
    ] {
        let from = if period == 3 { 48 } else { WIDTH };
        let stripes: Vec<_> = (0..from * from / 2)
            .map(|i| [if i % period == 1 { 0 } else { 192 }; 3])
            .collect();
        let raw = ffi::Settings {
            slices: 3,
            ten_bit: 1,
            matrix: 9,
            transfer: 16,
            ..target(width, height, false)
        };
        let view = ffi::View {
            source_pq: 1,
            ..Default::default()
        };
        let Some(out) = converted_with(&raw, &stripes, from, view, 1) else {
            return;
        };
        for (i, &pixel) in out[..width * height * 2]
            .as_chunks::<2>()
            .0
            .iter()
            .enumerate()
        {
            let code = u16::from_le_bytes(pixel) >> 6;
            assert!(
                code.abs_diff(expected[i % 3]) <= 3,
                "width {width}, pixel {i}, Y {code}"
            );
        }
    }
}
