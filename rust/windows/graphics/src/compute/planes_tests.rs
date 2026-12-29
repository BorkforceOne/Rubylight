//! The compute conversion for 10-bit native 4:4:4: its layout, and its samples beside D3D11's.

use super::*;
use crate::{
    capture::{ComGuard, Device, GpuImage, Image, Pixel},
    gpu_color,
};
use butterpollo_media_policy::rtsp::Negotiated;

/// Partial thread groups and rows that need padding.
const SIZE: (u32, u32) = (326, 180);
const LUMINANCE: [f32; 2] = [203., 1.];

#[test]
fn the_planes_are_stacked_in_one_shared_texture() {
    let layout = OutputLayout::Planes444;
    assert_eq!(layout.texture_format(), DXGI_FORMAT_R16_UINT);
    assert_eq!(layout.uav_formats(), &[DXGI_FORMAT_R16_UINT]);
    assert_eq!(layout.uav_count(), 1);
    assert_eq!(layout.rows(1080), 3240);
    assert_eq!(layout.heap_flags(), D3D12_HEAP_FLAG_SHARED);
    assert_eq!(layout.fence_flags(), D3D12_FENCE_FLAG_SHARED);
    assert_eq!(layout.shader_entry(), b"yuv444_planes_cs\0");
    assert_eq!(
        layout.menu_entry(false, 0),
        (&b"yuv444_planes_menu_cs\0"[..], [1, 1])
    );
    // One group writes all three planes of its 16x16 pixels.
    assert_eq!(layout.dispatch_groups(1920, 1080), (120, 68));
    assert_eq!(
        InitialPipeline::Planes444.shader_entry(),
        layout.shader_entry()
    );
    assert_eq!(InitialPipeline::Planes444.uav_range(), (0, 1));
    for other in [OutputLayout::Nv12, OutputLayout::P010, OutputLayout::Ayuv] {
        assert_eq!(other.rows(1080), 1080);
        assert_eq!(other.heap_flags(), D3D12_HEAP_FLAG_NONE);
        assert_eq!(other.fence_flags(), D3D12_FENCE_FLAG_NONE);
    }
}

#[test]
fn shared_linear_planes_have_a_padded_stride_and_one_typed_uav() {
    let layout = OutputLayout::Linear444;
    assert_eq!(layout.uav_formats(), &[DXGI_FORMAT_R16_UINT]);
    assert_eq!(layout.heap_flags(), D3D12_HEAP_FLAG_SHARED);
    assert_eq!(layout.fence_flags(), D3D12_FENCE_FLAG_SHARED);
    assert_eq!(layout.shader_entry(), b"yuv444_linear_cs\0");
    assert_eq!(
        InitialPipeline::Linear444.shader_entry(),
        layout.shader_entry()
    );
    assert_eq!(
        layout.menu_entry(false, 0),
        (&b"yuv444_linear_menu_cs\0"[..], [1, 1])
    );
    assert_eq!(linear_pitch(326), 768);
    assert_eq!(linear_elements(326, 180), 384 * 180 * 3);
    assert_eq!(linear_pitch(3840), 7680);
    assert_eq!(linear_elements(3840, 2160) * 2, 49_766_400);
}

#[test]
fn linear_dimensions_reject_odd_rows_and_excess_typed_elements() {
    for (width, height) in [(0, 2), (325, 180), (326, 181)] {
        assert!(planar::validate_planes444(width, height, true).is_err());
    }
    assert!(planar::validate_planes444(16384, 2730, true).is_ok());
    assert!(planar::validate_planes444(16384, 2732, true).is_err());
    assert!(planar::validate_planes444(16384, 2732, false).is_ok());
}

/// Bars whose colours all differ, over a ramp in every channel.
fn picture(hdr: bool) -> Image {
    let (width, height) = SIZE;
    let mut bytes = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let rgb = if y < 32 {
                [[0; 3], [255; 3], [255, 0, 0], [0, 0, 255]][(4 * x / width) as usize]
            } else {
                [x % 256, y, (x + 3 * y) % 256]
            };
            if hdr {
                // Half floats from 0 to 12.5, which is 1000 nits.
                for channel in rgb {
                    bytes.extend(((channel * 0x4a40 / 255) as u16).to_le_bytes());
                }
                bytes.extend(0x3c00u16.to_le_bytes());
            } else {
                bytes.extend([rgb[2] as u8, rgb[1] as u8, rgb[0] as u8, 255]);
            }
        }
    }
    Image {
        width,
        height,
        stride: width as usize * if hdr { 8 } else { 4 },
        bytes,
        pixel: if hdr { Pixel::RgbaF16 } else { Pixel::Bgra8 },
        captured: std::time::Instant::now(),
    }
}

#[test]
#[ignore = "isolated Windows GPU with D3D12 and typed R16_UINT stores"]
fn gpu_compute_planes_444_match_d3d11() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::new("")?;
    let compute = Compute::for_device(&gpu.device)?;
    for hdr in [false, true] {
        let config = Negotiated {
            codec: 1,
            width: SIZE.0,
            height: SIZE.1,
            yuv444: true,
            hdr,
            sdr_10bit: !hdr,
            csc_mode: 2,
            ..Default::default()
        };
        let image = GpuImage::upload_settled(&gpu, &picture(hdr))?;
        let source = (image.width, image.height, image.pixel);
        let mut reference = gpu_color::Converter::new(&gpu, &config, source)?;
        reference.set_luminance(LUMINANCE);
        let expected = gpu_color::readback(&gpu, reference.convert(&image)?.as_ref())?;
        let mut converter = Converter::new_planes444(compute.clone(), SIZE.0, SIZE.1, false)?;
        assert!(converter.enable_focus(16).is_err());
        converter.values = gpu_color::frame_constants(&config, &image, LUMINANCE);
        let opened = compute.open(&image.texture)?;
        let converted = converter.convert(&opened, format(image.pixel), None, &image)?;
        converted.wait()?;
        let bytes = readback::picture(&compute, &converted.texture)?;
        let samples = bytes.as_chunks::<2>().0.iter();
        let samples: Vec<_> = samples.map(|v| u16::from_le_bytes(*v)).collect();
        assert_eq!(samples.len(), (SIZE.0 * SIZE.1 * 3) as usize);
        assert_eq!(samples.len(), expected.len());
        for (at, (sample, code)) in samples.iter().zip(expected).enumerate() {
            assert_eq!(*sample, code << 6, "sample {at}, HDR {hdr}");
        }
    }
    Ok(())
}
