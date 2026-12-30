//! Synthetic pictures through the Vulkan converter, including on lavapipe.
use super::{converted, converted_with, ffi, target};

const WIDTH: usize = 32;
const SIZE: usize = WIDTH * 16;

/// A PQ desktop into the given BT.2020 transfer. Read the ten-bit codes from P010.
fn from_pq(buffer: bool, transfer: i32, pixels: &[[u8; 3]], width: usize) -> Option<Vec<u16>> {
    let raw = ffi::Settings {
        ten_bit: 1,
        matrix: 9,
        transfer,
        ..target(WIDTH, SIZE / WIDTH, buffer)
    };
    let view = ffi::View {
        source_pq: 1,
        white_nits: 203.,
        ..Default::default()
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
