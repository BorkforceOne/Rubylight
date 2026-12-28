//! Offscreen AMF transition test. No display, stream or installed driver is used.

use super::*;
use crate::capture::idd_push::direct_test_image;
use crate::encoder::Encoder;
use butterpollo_config::config::Config;
use std::time::{Duration, Instant};

/// Run the actual display shader and complete the write before the lease
/// escapes to the encoder. The paired-queue comparison tests fence ordering.
fn convert(queue: &Arc<Compute>, rgb: &GpuImage, tag: DirectRgb) -> Result<GpuImage> {
    let image = direct_test_image(&rgb.gpu, queue.clone(), tag)?;
    let device = &queue.device;
    let source = queue.open(&rgb.texture)?;
    let target = queue.open(&image.texture)?;
    let entry = crate::gpu_color::radeon_shader(tag.values(), false).context("no fixed shader")?;
    let prepared = driver::Pipeline::new(device, tag.ten_bit(), shader(entry)?)?;
    let direct = driver::Direct::new(device, tag, &prepared, 1)?;
    // SAFETY: the upload is complete, both textures are in COMMON, and the
    // new ring has no readers. Retain the list and resources on failure.
    unsafe {
        anyhow::ensure!(direct.supports_source(&source.GetDesc()));
        anyhow::ensure!(direct.supports_target(&target.GetDesc()));
        let kind = D3D12_COMMAND_LIST_TYPE_COMPUTE;
        let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(kind)?;
        let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, kind, &alloc, None)?;
        direct.record(&list, 0, &source, &target);
        list.Close()?;
        if let Err(error) = queue.execute(&list).and_then(|value| queue.wait(value)) {
            let mut work = RetainedWork::new(queue, &queue.queue);
            work.keep(&alloc);
            work.keep(&list);
            work.keep(&source);
            work.keep(&target);
            work.keep(&direct.pipeline);
            work.keep(&direct.root);
            work.keep(&direct.heap);
            work.finish(queue);
            return Err(error);
        }
    }
    Ok(image)
}

#[test]
#[ignore = "requires AMD AMF with HEVC Main and Main10, and shared NV12/P010 UAVs"]
fn gpu_amf_repeats_direct_frames_and_returns_to_rgb() -> Result<()> {
    let _com = crate::capture::ComGuard::new()?;
    let mut gpu = Device::new("")?;
    anyhow::ensure!(butterpollo_media_policy::encoder_gpu::is_amd(gpu.vendor));
    // The test supplies real scRGB codes. An attached SDR monitor would
    // otherwise mark the FP16 upload as an SDR advanced-color desktop.
    gpu.forget_color();
    let options = Config::parse("hdr_dynamic_metadata = false\n")?;
    for (hdr, pixel, format) in [
        (false, Pixel::Bgra8, "nv12"),
        (true, Pixel::RgbaF16, "p010"),
    ] {
        let config = Negotiated {
            width: 640,
            height: 384,
            codec: 1,
            hdr,
            sdr_tone_map: options.hdr_sdr_tone_map(),
            fps: 60,
            csc_mode: if hdr { 4 } else { 2 },
            bitrate_kbps: 12000,
            references: 1,
            ..Default::default()
        };
        let mut bars = Image {
            width: config.width,
            height: config.height,
            pixel,
            captured: Instant::now(),
            stride: 640 * if hdr { 8 } else { 4 },
            bytes: pattern::rgb(640, 1, hdr).repeat(384),
        };
        let mut rgb = GpuImage::upload_settled(&gpu, &bars)?;
        rgb.origin = 1;
        if hdr {
            // HDR dynamic metadata analyzes the direct-converted P010 surface on the host
            // compute queue, so the default config (`hdr_dynamic_metadata = true`) also
            // accepts direct conversion on this adapter.
            let encoder = Encoder::new_gpu(&config, &rgb)?;
            assert_eq!(encoder.backend(), "amf");
            assert!(encoder.converts_on_compute());
            assert!(encoder.direct_rgb(&rgb).is_some());
        }
        let queue = Compute::for_device_for_config(&gpu.device, &options)?;
        let mut encoder = Encoder::new_gpu_options(&config, &rgb, &options)?;
        assert_eq!(encoder.backend(), "amf");
        assert!(encoder.converts_on_compute());
        encoder.set_luminance(203., 1.);
        let constants = crate::gpu_color::frame_constants(&config, &rgb, [203., 1.]);
        let expected = DirectRgb::new(constants).map_err(|error| anyhow::anyhow!("{error}"))?;
        let tag = encoder
            .direct_rgb(&rgb)
            .context("native input was refused")?;
        assert_eq!(tag, expected);
        assert_eq!(tag.ten_bit(), hdr);
        // Different bars in the middle reveal a stale cached RGB repeat.
        bars.bytes.rotate_left(bars.stride / 2);
        let source = GpuImage::upload_settled(&gpu, &bars)?;
        let mut direct = convert(&queue, &source, tag)?;
        direct.origin = 2;
        let mut recovered = rgb.clone();
        recovered.origin = 3;
        let mut frames = vec![];
        for image in [&rgb, &direct, &recovered] {
            for repeat in 0..3 {
                encoder.set_repeat(repeat != 0);
                frames.extend(encoder.encode_gpu(image, repeat == 0, config.bitrate_kbps)?);
            }
            let deadline = Instant::now() + Duration::from_secs(3);
            while encoder.pending() {
                frames.extend(encoder.poll()?);
                anyhow::ensure!(Instant::now() < deadline, "AMF {format} output timed out");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        assert_eq!(frames.len(), 9);
        for (index, frame) in frames.iter().enumerate() {
            assert!(!frame.bytes.is_empty());
            assert_eq!(frame.idr, index % 3 == 0);
        }
        if let Some(directory) = std::env::var_os("BUTTERPOLLO_TEST_DIRECT_DIRECTORY") {
            let path = std::path::PathBuf::from(directory).join(format!("{format}.hevc"));
            let bytes: Vec<_> = frames
                .iter()
                .flat_map(|frame| frame.bytes.iter().copied())
                .collect();
            std::fs::write(path, bytes)?;
        }
        println!("AMF HEVC {format} RGB/direct/RGB, nine frames with repeats and three IDRs");
    }
    Ok(())
}
