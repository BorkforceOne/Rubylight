//! D3D12 PyroWave shader comparison with synthetic captures and no encoder or stream.
use super::*;
use windows::Win32::Graphics::Direct3D12::{D3D12_FENCE_FLAG_NONE, ID3D12Fence};

#[test]
#[ignore = "requires an idle AMD D3D12 GPU with R8 and R16 UAV support"]
fn gpu_d3d12_fixed_pyro_pixels_and_timing() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::new("")?;
    assert_eq!(gpu.vendor, AMD_VENDOR);
    let queue = crate::compute::Compute::for_device(&gpu.device)?;
    // SAFETY: The test holds the live device for all work on the fence.
    let fence: ID3D12Fence = unsafe { queue.device.CreateFence(0, D3D12_FENCE_FLAG_NONE)? };
    let mut value = 0;
    for (pixel, hdr, sdr_tone_map) in [
        (Pixel::Bgra8, false, false),
        (Pixel::RgbaF16, false, true),
        (Pixel::RgbaF16, true, false),
        (Pixel::Rgba10Pq, true, false),
    ] {
        for (from, [width, height]) in [
            ([1920, 1080], [1920, 1080]),
            ([3840, 2160], [3840, 2160]),
            ([3840, 2160], [1920, 1080]),
            ([2560, 1440], [1920, 1080]),
            ([3840, 2160], [1280, 720]),
            ([1280, 720], [1920, 1080]),
        ] {
            let source = GpuImage::upload_settled(&gpu, &picture(pixel, from))?;
            let opened = queue.open(&source.texture)?;
            let config = butterpollo_media_policy::rtsp::Negotiated {
                width,
                height,
                codec: 3,
                hdr,
                sdr_tone_map,
                ..Default::default()
            };
            let mut values = constants(&config, (from[0], from[1], pixel), [203., 1.25], None);
            for yuv444 in [false, true] {
                values[11] = u32::from(yuv444);
                // The stream keeps the general shader where that one is as fast.
                let has_shader = radeon_shader(&values, true).is_some();
                let textures = planar_textures(
                    &gpu,
                    &butterpollo_media_policy::rtsp::Negotiated {
                        yuv444,
                        ..config.clone()
                    },
                )?;
                let mut target = crate::compute::Planes {
                    planes: [
                        queue.open(&textures[0])?,
                        queue.open(&textures[1])?,
                        queue.open(&textures[2])?,
                    ],
                    format: if hdr {
                        DXGI_FORMAT_R16_UNORM
                    } else {
                        DXGI_FORMAT_R8_UNORM
                    },
                    fence: fence.clone(),
                    after: value,
                    done: value,
                };
                let wait = |at| crate::compute::wait_fence(&fence, at);
                let mut times = Vec::new();
                let mut expected: Vec<Vec<u16>> = Vec::new();
                for specialized in [false, true, true, false] {
                    let mut converter =
                        crate::compute::Converter::new_planar(queue.clone(), width, height, hdr)?;
                    converter.values = values;
                    if specialized {
                        converter.prefer_fixed_shader();
                        if has_shader {
                            converter.wait_for_fixed_shader(true)?;
                        }
                    }
                    let mut convert = || {
                        target.after = value;
                        value += 1;
                        target.done = value;
                        converter.convert_planes(
                            &opened,
                            crate::compute::format(pixel),
                            None,
                            None,
                            &target,
                            Some(&source),
                        )?;
                        Ok(value)
                    };
                    if times.len() < 2 {
                        wait(convert()?)?;
                        for (i, plane) in textures.iter().enumerate() {
                            let actual = codes(&gpu, plane, hdr)?;
                            assert!(actual.iter().max() > actual.iter().min(), "empty plane {i}");
                            if specialized {
                                assert_eq!(
                                    differences(&expected[i], &actual),
                                    None,
                                    "{pixel:?} {from:?} to {width}x{height}, 444 {yuv444}, plane {i}"
                                );
                            } else {
                                expected.push(actual);
                            }
                        }
                    }
                    times.push(sdr_tone_map_timing::time_on_queue(&queue, convert, wait)?);
                    assert_eq!(
                        converter.fixed_shader(true).is_some(),
                        specialized && has_shader
                    );
                }
                eprintln!(
                    "PyroWave {pixel:?} hdr {hdr} 444 {yuv444} {from:?} to {width}x{height}: D3D12 ABBA ms {times:?}"
                );
            }
        }
    }
    Ok(())
}
