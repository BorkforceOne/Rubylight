//! Frame crop, downscale, encoding, and pixel-delta diffing helpers for
//! `screen_capture` and `wait_for_visual_change`.

use std::io::Cursor;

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
}
