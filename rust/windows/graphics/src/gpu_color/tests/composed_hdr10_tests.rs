//! HDR10 codes that Windows took for sRGB (`Pixel::RgbaF16Pq`): the GPU gives them back.

use super::*;
use crate::color::{METHOD_B_PATCHES, compose_code, scrgb_pq10};

/// `colours` as an HDR10 game draws them, twice: as a display Windows knows to carry HDR10 hands
/// them over (10-bit codes), and as Windows composes the same codes without a colour space, sRGB
/// with white at `white` nits.
fn labelled_and_composed(
    colours: &[[f32; 3]],
    patch: usize,
    height: usize,
    white: f32,
) -> [Image; 2] {
    let width = colours.len() * patch;
    let mut labelled = Vec::with_capacity(width * height * 4);
    let mut composed = Vec::with_capacity(width * height * 8);
    for index in 0..width * height {
        let codes = scrgb_pq10(colours[(index % width) / patch]);
        let [r, g, b] = codes.map(u32::from);
        labelled.extend_from_slice(&(r | (g << 10) | (b << 20) | (3 << 30)).to_le_bytes());
        for code in codes {
            let linear = compose_code(f32::from(code) / 1023., white / 80.);
            composed.extend_from_slice(&half::f16::from_f32(linear).to_le_bytes());
        }
        composed.extend_from_slice(&half::f16::ONE.to_le_bytes());
    }
    [
        (labelled, 4, Pixel::Rgba10Pq),
        (composed, 8, Pixel::RgbaF16),
    ]
    .map(|(bytes, size, pixel)| Image {
        width: width as u32,
        height: height as u32,
        stride: width * size,
        bytes,
        pixel,
        captured: Instant::now(),
    })
}

fn stream(width: u32, height: u32) -> butterpollo_media_policy::rtsp::Negotiated {
    butterpollo_media_policy::rtsp::Negotiated {
        width,
        height,
        codec: 1,
        ..Default::default()
    }
}

#[test]
fn codes_taken_for_srgb_have_their_own_shader_source() {
    let mut config = stream(64, 64);
    let source = (64, 64, Pixel::RgbaF16Pq);
    // An SDR stream needs the tone mapping, as for a display that says HDR10.
    assert!(validate_source(&config, source).is_err());
    config.sdr_tone_map = true;
    assert!(validate_source(&config, source).is_ok());
    config.sdr_tone_map = false;
    config.hdr = true;
    assert!(validate_source(&config, source).is_ok());
    let values = constants(&config, source, [280., 1.], None);
    assert_eq!(values[4], 3);
    // The brightness Windows composed them at.
    assert_eq!(values[9], 3.5f32.to_bits());
}

#[test]
#[ignore = "requires a D3D11 GPU with native P010 render views and D3D12 compute"]
fn gpu_streams_hdr10_codes_taken_for_srgb_like_a_labelled_capture() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::new("")?;
    let compute = crate::compute::Compute::for_device(&gpu.device)?;
    let mut colours: Vec<[f32; 3]> = METHOD_B_PATCHES.iter().map(|(rgb, _)| *rgb).collect();
    colours.push([125.; 3]);
    // The colours on the edge of BT.709, which the tone mapping's gamut limiting moves by several
    // codes for the 0.06 of a PQ code FP16 rounds off: `color`'s test of an HDR10 capture leaves
    // the same ones out. The HDR streams compare them.
    let mut inside = colours.clone();
    inside.remove(13);
    inside.drain(9..=11);
    for white in [80., 200., 480., 1000.] {
        let hdr = |hdr_format| butterpollo_media_policy::rtsp::Negotiated {
            hdr: true,
            hdr_format,
            ..stream(0, 0)
        };
        let mapped = butterpollo_media_policy::rtsp::Negotiated {
            sdr_10bit: true,
            csc_mode: 2,
            sdr_tone_map: true,
            ..stream(0, 0)
        };
        for (what, colours, shrink, config) in [
            ("HDR10", &colours, 1, hdr(0)),
            ("HDR10 at half the size", &colours, 2, hdr(0)),
            ("HLG", &colours, 1, hdr(2)),
            ("SDR, tone mapped", &inside, 1, mapped),
        ] {
            let images = labelled_and_composed(colours, 64, 64, white);
            let (width, height) = (images[0].width, images[0].height);
            let config = butterpollo_media_policy::rtsp::Negotiated {
                width: width / shrink,
                height: height / shrink,
                ..config
            };
            let mut outputs = vec![];
            for image in &images {
                let mut picture = GpuImage::upload_settled(&gpu, image)?;
                picture.gpu.forget_color();
                if let Some(read) = picture.read_as_hdr10() {
                    picture = read;
                }
                let source = (width, height, picture.pixel);
                let mut graphics = Converter::new(&gpu, &config, source)?;
                graphics.set_luminance([white, 1.]);
                let d3d11 = readback(&gpu, graphics.convert(&picture)?.as_ref())?;
                let mut converter = crate::compute::Converter::new(
                    compute.clone(),
                    config.width,
                    config.height,
                    true,
                )?;
                converter.values = constants(&config, source, [white, 1.], None);
                let opened = compute.open(&picture.texture)?;
                let converted = converter.convert(
                    &opened,
                    crate::compute::format(picture.pixel),
                    None,
                    &picture,
                )?;
                converted.wait()?;
                let d3d12 = readback_compute(&compute, &converted.texture)?;
                outputs.push((picture.pixel, [("D3D11", d3d11), ("D3D12", d3d12)]));
            }
            assert_eq!(outputs[0].0, Pixel::Rgba10Pq);
            assert_eq!(outputs[1].0, Pixel::RgbaF16Pq);
            let [(_, labelled), (_, composed)] = &outputs[..] else {
                unreachable!()
            };
            for ((path, labelled), (_, composed)) in labelled.iter().zip(composed) {
                assert_eq!(labelled.len(), composed.len());
                let worst = labelled
                    .iter()
                    .zip(composed)
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap_or_default();
                println!("{path} {what}, Windows white {white}: worst difference {worst} codes");
                assert!(
                    worst <= 2,
                    "{path} {what}, Windows white {white}: {worst} codes"
                );
            }
        }
    }
    Ok(())
}
