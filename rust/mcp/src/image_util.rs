//! Frame crop, downscale, encoding, and pixel-delta diffing helpers for
//! `screen_capture` and `wait_for_visual_change`.

use std::io::Cursor;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType;
use image::{ColorType, DynamicImage, ImageEncoder, RgbaImage};
use rubylight_native_api::mcp_ipc::{CaptureCrop, CaptureFormat, FrameCaptureResult};

/// Per-channel absolute difference threshold above which a pixel counts as
/// changed (suppresses single-bit encoder/dither noise).
const PIXEL_DELTA_CHANNEL_THRESHOLD: u8 = 4;

/// Decoded RGBA frame paired with metadata from the bridge.
#[derive(Clone)]
pub struct DecodedFrame {
    pub image: RgbaImage,
    pub frame_hash: u64,
    pub seq: u64,
    pub timestamp_ms: u64,
}

/// Returns current Unix epoch time in milliseconds.
pub fn current_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Computes lowercase hex FIPS 180-4 SHA-256 digest without external crates.
pub fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for chunk in padded.as_chunks::<64>().0 {
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut digest = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        digest[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    hex::encode(digest)
}

/// Returns `true` when every pixel in `img` is uniform (within a small
/// channel tolerance of the first pixel), indicating a blank/solid frame.
pub fn is_blank_frame(img: &RgbaImage) -> bool {
    let raw = img.as_raw();
    if raw.len() < 4 {
        return true;
    }
    let first = [raw[0], raw[1], raw[2], raw[3]];
    for px in raw.as_chunks::<4>().0 {
        if px[0].abs_diff(first[0]) > PIXEL_DELTA_CHANNEL_THRESHOLD
            || px[1].abs_diff(first[1]) > PIXEL_DELTA_CHANNEL_THRESHOLD
            || px[2].abs_diff(first[2]) > PIXEL_DELTA_CHANNEL_THRESHOLD
        {
            return false;
        }
    }
    true
}

/// Returns the pre-encoded compressed payload from a bridge capture response
/// when present and format metadata is available.
pub fn capture_encoded_payload(capture: &FrameCaptureResult) -> Option<(EncodedImage, Vec<u8>)> {
    let b64 = capture.encoded_base64.as_ref()?;
    let format = capture.format?;
    let bytes = BASE64_STANDARD.decode(b64).ok()?;
    Some((
        EncodedImage {
            width: capture.width,
            height: capture.height,
            format,
            mime_type: mime_type_for(format),
            base64_data: b64.clone(),
        },
        bytes,
    ))
}

/// Encoded image ready for MCP `ImageContent`.
pub struct EncodedImage {
    pub width: u32,
    pub height: u32,
    pub format: CaptureFormat,
    pub mime_type: &'static str,
    pub base64_data: String,
}

/// Returns the MIME type for a [`CaptureFormat`].
pub fn mime_type_for(format: CaptureFormat) -> &'static str {
    match format {
        CaptureFormat::Webp => "image/webp",
        CaptureFormat::Jpeg => "image/jpeg",
        CaptureFormat::Png => "image/png",
    }
}

/// Decodes a bridge [`FrameCaptureResult`] into an [`RgbaImage`].
///
/// Prefers `rgba_base64` when present and falls back to decoding
/// `encoded_base64` via `image`.
pub fn decode_capture_to_rgba(capture: &FrameCaptureResult) -> Result<DecodedFrame, String> {
    decode_capture_to_rgba_with_ts(capture, 0)
}

/// Decodes a bridge [`FrameCaptureResult`] with an explicit capture timestamp.
pub fn decode_capture_to_rgba_with_ts(
    capture: &FrameCaptureResult,
    timestamp_ms: u64,
) -> Result<DecodedFrame, String> {
    if let Some(rgba_b64) = &capture.rgba_base64 {
        let bytes = BASE64_STANDARD
            .decode(rgba_b64)
            .map_err(|err| format!("invalid rgba_base64 payload: {err}"))?;
        let expected = (capture.width as usize)
            .checked_mul(capture.height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "frame dimensions overflow RGBA buffer size".to_owned())?;
        if bytes.len() != expected {
            return Err(format!(
                "RGBA byte length mismatch (expected {expected}, got {})",
                bytes.len()
            ));
        }
        let image = RgbaImage::from_raw(capture.width, capture.height, bytes)
            .ok_or_else(|| "failed to construct RgbaImage from raw pixels".to_owned())?;
        return Ok(DecodedFrame {
            image,
            frame_hash: capture.frame_hash,
            seq: capture.seq,
            timestamp_ms,
        });
    }

    if let Some(encoded_b64) = &capture.encoded_base64 {
        let bytes = BASE64_STANDARD
            .decode(encoded_b64)
            .map_err(|err| format!("invalid encoded_base64 payload: {err}"))?;
        let dyn_img = image::load_from_memory(&bytes)
            .map_err(|err| format!("failed to decode encoded frame: {err}"))?;
        return Ok(DecodedFrame {
            image: dyn_img.to_rgba8(),
            frame_hash: capture.frame_hash,
            seq: capture.seq,
            timestamp_ms,
        });
    }

    Err("bridge returned neither rgba_base64 nor encoded_base64 frame data".to_owned())
}

/// Applies optional crop and aspect-preserving downscale (`max_width`) to an
/// [`RgbaImage`]. Rejects zero-size or out-of-bounds crop rectangles.
pub fn crop_and_resize(
    img: &RgbaImage,
    crop: Option<CaptureCrop>,
    max_width: Option<u32>,
) -> Result<RgbaImage, String> {
    let cropped = match crop {
        Some(rect) => {
            if rect.width == 0 || rect.height == 0 {
                return Err("crop width and height must be nonzero".to_owned());
            }
            let end_x = rect
                .x
                .checked_add(rect.width)
                .ok_or_else(|| "crop x + width overflow".to_owned())?;
            let end_y = rect
                .y
                .checked_add(rect.height)
                .ok_or_else(|| "crop y + height overflow".to_owned())?;
            if end_x > img.width() || end_y > img.height() {
                return Err(format!(
                    "crop rectangle ({}, {}, {}x{}) exceeds frame bounds ({}x{})",
                    rect.x,
                    rect.y,
                    rect.width,
                    rect.height,
                    img.width(),
                    img.height()
                ));
            }
            image::imageops::crop_imm(img, rect.x, rect.y, rect.width, rect.height).to_image()
        }
        None => img.clone(),
    };

    if let Some(target_max_w) = max_width {
        if target_max_w == 0 {
            return Err("max_width must be nonzero".to_owned());
        }
        if cropped.width() > target_max_w {
            let scale = f64::from(target_max_w) / f64::from(cropped.width());
            let target_h = (f64::from(cropped.height()) * scale).round().max(1.0) as u32;
            return Ok(image::imageops::resize(
                &cropped,
                target_max_w,
                target_h,
                FilterType::Triangle,
            ));
        }
    }

    Ok(cropped)
}

/// Encodes an [`RgbaImage`] into `format` (`webp`, `jpeg`, or `png`) and returns
/// base64-encoded bytes plus MIME metadata.
pub fn encode_image(img: &RgbaImage, format: CaptureFormat) -> Result<EncodedImage, String> {
    let width = img.width();
    let height = img.height();
    let mut bytes = Vec::new();
    let mut cursor = Cursor::new(&mut bytes);

    match format {
        CaptureFormat::Png => {
            let encoder = PngEncoder::new(&mut cursor);
            encoder
                .write_image(img.as_raw(), width, height, ColorType::Rgba8.into())
                .map_err(|err| format!("PNG encode failed: {err}"))?;
        }
        CaptureFormat::Jpeg => {
            let rgb = DynamicImage::ImageRgba8(img.clone()).to_rgb8();
            let mut encoder = JpegEncoder::new_with_quality(&mut cursor, 85);
            encoder
                .encode(rgb.as_raw(), width, height, ColorType::Rgb8.into())
                .map_err(|err| format!("JPEG encode failed: {err}"))?;
        }
        CaptureFormat::Webp => {
            let encoder = WebPEncoder::new_lossless(&mut cursor);
            encoder
                .encode(img.as_raw(), width, height, ColorType::Rgba8.into())
                .map_err(|err| format!("WebP encode failed: {err}"))?;
        }
    }

    Ok(EncodedImage {
        width,
        height,
        format,
        mime_type: mime_type_for(format),
        base64_data: BASE64_STANDARD.encode(&bytes),
    })
}

/// Computes the percentage (`0.0..=100.0`) of changed pixels between `baseline`
/// and `current` inside optional `region`.
///
/// If dimensions differ, returns `100.0`.
pub fn pixel_diff_pct(
    baseline: &RgbaImage,
    current: &RgbaImage,
    region: Option<CaptureCrop>,
) -> Result<f64, String> {
    if baseline.dimensions() != current.dimensions() {
        return Ok(100.0);
    }

    let (x0, y0, w, h) = match region {
        Some(rect) => {
            if rect.width == 0 || rect.height == 0 {
                return Err("region width and height must be nonzero".to_owned());
            }
            let end_x = rect
                .x
                .checked_add(rect.width)
                .ok_or_else(|| "region x + width overflow".to_owned())?;
            let end_y = rect
                .y
                .checked_add(rect.height)
                .ok_or_else(|| "region y + height overflow".to_owned())?;
            if end_x > current.width() || end_y > current.height() {
                return Err(format!(
                    "region ({}, {}, {}x{}) exceeds frame bounds ({}x{})",
                    rect.x,
                    rect.y,
                    rect.width,
                    rect.height,
                    current.width(),
                    current.height()
                ));
            }
            (rect.x, rect.y, rect.width, rect.height)
        }
        None => (0, 0, current.width(), current.height()),
    };

    let total = u64::from(w) * u64::from(h);
    if total == 0 {
        return Ok(0.0);
    }

    let mut changed: u64 = 0;
    let base_raw = baseline.as_raw();
    let curr_raw = current.as_raw();
    let stride = (current.width() as usize) * 4;

    for y in y0..(y0 + h) {
        let row_start = (y as usize) * stride;
        for x in x0..(x0 + w) {
            let i = row_start + (x as usize) * 4;
            let dr = base_raw[i].abs_diff(curr_raw[i]);
            let dg = base_raw[i + 1].abs_diff(curr_raw[i + 1]);
            let db = base_raw[i + 2].abs_diff(curr_raw[i + 2]);
            let da = base_raw[i + 3].abs_diff(curr_raw[i + 3]);
            if dr > PIXEL_DELTA_CHANNEL_THRESHOLD
                || dg > PIXEL_DELTA_CHANNEL_THRESHOLD
                || db > PIXEL_DELTA_CHANNEL_THRESHOLD
                || da > PIXEL_DELTA_CHANNEL_THRESHOLD
            {
                changed += 1;
            }
        }
    }

    Ok((changed as f64 / total as f64) * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn crop_resize_and_encode_all_formats() {
        let mut img = RgbaImage::from_pixel(64, 32, Rgba([20, 120, 220, 255]));
        for x in 0..16 {
            img.put_pixel(x, 0, Rgba([255, 0, 0, 255]));
        }

        let out = crop_and_resize(
            &img,
            Some(CaptureCrop {
                x: 0,
                y: 0,
                width: 32,
                height: 16,
            }),
            Some(16),
        )
        .expect("crop and resize");
        assert_eq!(out.dimensions(), (16, 8));

        for fmt in [CaptureFormat::Png, CaptureFormat::Jpeg, CaptureFormat::Webp] {
            let enc = encode_image(&out, fmt).expect("encode");
            assert_eq!(enc.width, 16);
            assert_eq!(enc.height, 8);
            assert!(!enc.base64_data.is_empty());
            let decoded = BASE64_STANDARD.decode(&enc.base64_data).expect("b64");
            let back = image::load_from_memory(&decoded).expect("round-trip decode");
            assert_eq!((back.width(), back.height()), (16, 8));
        }
    }

    #[test]
    fn pixel_diff_pct_respects_region_and_threshold() {
        let a = RgbaImage::from_pixel(10, 10, Rgba([100, 100, 100, 255]));
        let mut b = a.clone();
        // Sub-threshold noise ignored.
        b.put_pixel(0, 0, Rgba([102, 100, 100, 255]));
        assert_eq!(pixel_diff_pct(&a, &b, None).expect("diff"), 0.0);

        // Change 4 pixels in top-left 2x2 quadrant.
        for y in 0..2 {
            for x in 0..2 {
                b.put_pixel(x, y, Rgba([255, 0, 0, 255]));
            }
        }
        let full = pixel_diff_pct(&a, &b, None).expect("full diff");
        assert!((full - 4.0).abs() < 0.001);

        let inside = pixel_diff_pct(
            &a,
            &b,
            Some(CaptureCrop {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            }),
        )
        .expect("inside diff");
        assert!((inside - 100.0).abs() < 0.001);

        let outside = pixel_diff_pct(
            &a,
            &b,
            Some(CaptureCrop {
                x: 5,
                y: 5,
                width: 5,
                height: 5,
            }),
        )
        .expect("outside diff");
        assert_eq!(outside, 0.0);
    }

    #[test]
    fn sha256_vectors_and_blank_frame_check() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let blank = RgbaImage::from_pixel(8, 8, Rgba([0, 0, 0, 255]));
        assert!(is_blank_frame(&blank));

        let mut non_blank = blank;
        non_blank.put_pixel(3, 4, Rgba([200, 200, 200, 255]));
        assert!(!is_blank_frame(&non_blank));
    }
}
