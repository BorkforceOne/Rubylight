//! Colour bars and a repeatable, less compressible field for the copy comparison.

/// The first 32 rows are black, white, red and blue bars. The rest contain
/// fine detail in all channels. scRGB 12.5 is 1000 nits.
pub(super) fn rgb(width: usize, height: usize, hdr: bool) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(width * height * if hdr { 8 } else { 4 });
    let mut noise = 0x7ab5_3869u32;
    for y in 0..height {
        for x in 0..width {
            let [r, g, b] = if y < 32 {
                [[0; 3], [255; 3], [255, 0, 0], [0, 0, 255]][4 * x / width]
            } else {
                noise ^= noise << 13;
                noise ^= noise >> 17;
                noise ^= noise << 5;
                let [r, g, b, _] = noise.to_le_bytes();
                [r, g, b]
            };
            if hdr {
                for channel in [r, g, b] {
                    // Monotone half codes up to 0x4a40 (12.5), alpha 1.
                    let code = u32::from(channel) * 0x4a40 / 255;
                    bytes.extend((code as u16).to_le_bytes());
                }
                bytes.extend(0x3c00u16.to_le_bytes());
            } else {
                bytes.extend([b, g, r, 255]);
            }
        }
    }
    bytes
}

/// Probe the interior of each bar, away from the co-sited chroma filter's edges.
/// Limited-range BT.709 for SDR, scRGB primaries converted to BT.2020 then PQ
/// for HDR. Allow one code for the GPU transfer function.
pub(super) fn check(bytes: &[u8], width: usize, height: usize, hdr: bool) -> bool {
    let pixels = width * height;
    if bytes.len() != pixels * 3 / 2 * if hdr { 2 } else { 1 } {
        return false;
    }
    let code = |i: usize| {
        if hdr {
            u16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]) >> 6
        } else {
            u16::from(bytes[i])
        }
    };
    let expected = if hdr {
        [
            [64, 512, 512],
            [723, 512, 512],
            [523, 424, 620],
            [385, 690, 549],
        ]
    } else {
        [
            [16, 128, 128],
            [235, 128, 128],
            [63, 102, 240],
            [32, 240, 118],
        ]
    };
    expected.iter().enumerate().all(|(bar, reference)| {
        let x = width * (2 * bar + 1) / 8;
        let y = width * 8 + x;
        let uv = pixels + width * 4 + (x & !1);
        [code(y), code(uv), code(uv + 1)]
            .iter()
            .zip(reference)
            .all(|(actual, &want)| actual.abs_diff(want) <= 1)
    })
}

#[test]
fn direct_colour_checks() {
    for hdr in [false, true] {
        let input = rgb(64, 64, hdr);
        let step = if hdr { 8 } else { 4 };
        assert_eq!(input.len(), 64 * 64 * step);
        if hdr {
            assert_eq!(
                &input[40 * step..41 * step],
                &[0x40, 0x4a, 0, 0, 0, 0, 0, 0x3c]
            );
        } else {
            assert_eq!(&input[40 * step..41 * step], &[0, 0, 255, 255]);
        }
        let mut output = vec![0u8; 64 * 64 * 3 / 2 * if hdr { 2 } else { 1 }];
        let (y, uv) = if hdr {
            (
                [64u16, 723, 523, 385],
                [512u16, 512, 512, 512, 424, 620, 690, 549],
            )
        } else {
            ([16, 235, 63, 32], [128, 128, 128, 128, 102, 240, 240, 118])
        };
        for (i, code) in y.into_iter().chain(uv).enumerate() {
            let at = if i < 4 {
                64 * 8 + 8 + i * 16
            } else {
                4096 + 64 * 4 + 8 + (i - 4) / 2 * 16 + i % 2
            };
            if hdr {
                output[at * 2..at * 2 + 2].copy_from_slice(&(code << 6).to_le_bytes());
            } else {
                output[at] = code as u8;
            }
        }
        assert!(check(&output, 64, 64, hdr));
        assert!(!check(&output[..output.len() - 1], 64, 64, hdr));
        let red = (4096 + 64 * 4 + 40) * if hdr { 2 } else { 1 };
        output[red..red + if hdr { 4 } else { 2 }].rotate_left(if hdr { 2 } else { 1 });
        assert!(!check(&output, 64, 64, hdr));
    }
}
