//! Native 10-bit 4:4:4 converted on the compute queue: on by default, and every way back to the
//! usual conversion. A stand-in takes the place of the D3D12 work, and driver doubles that of CUDA
//! and NVENC. The last test needs an NVIDIA card.

use super::*;
use crate::capture::{ComGuard, Pixel};
use beside::{Convert, Converted, Picture, Planes};
use butterpollo_media_policy::nvenc_444::{NOT_SHARED, SETTING};
use butterpollo_media_policy::{RecordedWarnings, WarningSink};
use cuda::compute::{Importer, tests as external};
use cuda::tests::{fake_context, with_fake};
use std::sync::atomic::{AtomicUsize, Ordering};

const PICTURES: usize = 5;
/// The textures the stand-in has, which it uses in turn.
const TEXTURES: usize = 3;

#[derive(Default)]
struct Counts {
    converted: AtomicUsize,
    dropped: AtomicUsize,
}

struct StandIn {
    counts: Arc<Counts>,
    fails_at: Option<usize>,
    device_lost: bool,
}

impl Convert for StandIn {
    fn convert(&mut self, picture: &Picture<'_>) -> Result<Converted> {
        let at = self.counts.converted.fetch_add(1, Ordering::SeqCst);
        if self.fails_at == Some(at) {
            if self.device_lost {
                let loss = crate::device_loss::DeviceLost(
                    windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_REMOVED.0,
                );
                return Err(
                    anyhow::anyhow!("D3D12 device lost during compute conversion").context(loss),
                );
            }
            anyhow::bail!("the stand-in lost the picture");
        }
        assert!(picture.config.yuv444 && picture.config.ten_bit());
        Ok(Converted {
            texture: None,
            key: 0x700 + at % TEXTURES,
            shared: external::shared_with_fence(at as u64 + 1),
            values: [0; 20],
        })
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.counts.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

fn stream() -> Negotiated {
    Negotiated {
        width: 64,
        height: 64,
        sdr_10bit: true,
        ..native_444(1, false)
    }
}

/// An encoder with a CUDA session, which its own creation would need NVIDIA's driver for.
fn encoder(gpu: &Device) -> Result<(Encoder, Arc<RecordedWarnings>)> {
    reset();
    cuda::tests::reset();
    external::refuse("");
    external::set_semaphores(true);
    let recorded = Arc::new(RecordedWarnings::default());
    let warnings: Arc<dyn WarningSink> = recorded.clone();
    let config = stream();
    let mut encoder = Encoder::new_with_runtime(
        &Negotiated {
            yuv444: false,
            ..config.clone()
        },
        gpu.clone(),
        &Config::default(),
        &warnings,
        None,
        Arc::new(Runtime {
            _library: None,
            create,
            maximum: ApiVersion(13, 0),
        }),
    )?;
    encoder.session = opt_tests::open_cuda(&config, fake_context(true))?;
    encoder.config = config;
    Ok((encoder, recorded))
}

fn with_stand_in(
    gpu: &Device,
    fails_at: Option<usize>,
) -> Result<(Encoder, Arc<RecordedWarnings>, Arc<Counts>)> {
    let (mut encoder, warnings) = encoder(gpu)?;
    let counts = Arc::new(Counts::default());
    encoder.beside_for_test(Box::new(StandIn {
        counts: counts.clone(),
        fails_at,
        device_lost: false,
    }))?;
    Ok((encoder, warnings, counts))
}

fn picture(gpu: &Device, shade: usize) -> Result<GpuImage> {
    GpuImage::upload_settled(
        gpu,
        &Image {
            width: 64,
            height: 64,
            stride: 64 * 4,
            bytes: vec![40u8.wrapping_mul(shade as u8); 64 * 64 * 4],
            captured: Instant::now(),
            pixel: Pixel::Bgra8,
        },
    )
}

/// [`PICTURES`] through `encoder`: how many came out.
fn run(encoder: &mut Encoder, gpu: &Device, before: impl Fn(usize)) -> Result<usize> {
    let mut encoded = 0;
    for at in 0..PICTURES {
        before(at);
        encoded += encoder
            .encode_gpu(&picture(gpu, at)?, at == 0, 20_000)?
            .len();
    }
    encoder.session.drain_within(COMPLETION_TIMEOUT)?;
    Ok(encoded + encoder.poll()?.len())
}

fn messages(warnings: &RecordedWarnings) -> Vec<String> {
    let warnings = warnings.snapshot().into_iter().map(|warning| {
        assert_eq!(warning.code, "encoder_conversion");
        warning.message
    });
    warnings.collect()
}

/// Waits for the thread that ends a stopped conversion.
fn wait_dropped(counts: &Counts) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while counts.dropped.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(counts.dropped.load(Ordering::SeqCst), 1);
}

fn count(event: &str) -> usize {
    with_fake(|f| f.events.iter().filter(|known| **known == event).count())
}

/// After the encoder went: no NVENC resource is left, and all CUDA memory is free but `lost`.
fn assert_gone(lost: usize) {
    assert_clean();
    assert_eq!(count("free") + lost, with_fake(|f| f.allocations));
    with_fake(|f| assert_eq!(f.pushes, f.pops));
}

#[test]
fn off_is_the_usual_conversion_call_by_call() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::warp_for_test()?;
    let mut traces = Vec::new();
    for asked in [
        None,
        Some("nvenc_cuda_444_compute = off\n"),
        Some("nvenc_cuda_444_compute = false\n"),
    ] {
        let (mut encoder, warnings) = encoder(&gpu)?;
        if let Some(settings) = asked {
            encoder.convert_beside(&Config::parse(settings)?, true);
        }
        assert!(!encoder.converts_on_compute());
        assert_eq!(run(&mut encoder, &gpu, |_| ())?, PICTURES);
        assert!(!encoder.converts_on_compute() && !encoder.compute_fell_back());
        assert!(messages(&warnings).is_empty());
        drop(encoder);
        assert_gone(0);
        assert_eq!(count("import"), 0);
        traces.push((
            state(|d| d.calls.clone()),
            with_fake(|f| {
                (
                    std::mem::take(&mut f.events),
                    std::mem::take(&mut f.map_streams),
                    std::mem::take(&mut f.async_copy_streams),
                )
            }),
        ));
    }
    assert!(!traces[0].1.1.is_empty(), "D3D11 textures were mapped");
    assert!(traces[0] == traces[1] && traces[0] == traces[2]);
    Ok(())
}

#[test]
fn a_demoted_stream_is_not_asked_again() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::warp_for_test()?;
    let (mut encoder, warnings) = encoder(&gpu)?;
    encoder.convert_beside(&Config::parse(&format!("{SETTING} = true\n"))?, false);
    assert!(!encoder.converts_on_compute());
    assert!(messages(&warnings).is_empty());
    Ok(())
}

#[test]
fn pictures_reach_nvenc_through_cuda_memory_and_never_through_d3d11() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::warp_for_test()?;
    let (mut encoder, warnings, counts) = with_stand_in(&gpu, None)?;
    assert!(encoder.converts_on_compute());
    assert_eq!(run(&mut encoder, &gpu, |_| ())?, PICTURES);
    assert_eq!(counts.converted.load(Ordering::SeqCst), PICTURES);
    assert!(encoder.converts_on_compute() && !encoder.compute_fell_back());
    assert!(messages(&warnings).is_empty());
    // Memory, external-memory import, semaphore import and NVENC registration once per texture;
    // GPU semaphore wait + async copy once per picture, with zero per-frame CPU sync.
    assert_eq!(encoder.session.slots.len(), TEXTURES);
    assert_eq!(count("import"), TEXTURES);
    assert_eq!(count("import_sem"), TEXTURES);
    assert_eq!(count("wait_sem"), PICTURES);
    assert_eq!(count("sync"), 0);
    assert_eq!(count("destroy"), 0);
    state(|d| {
        assert_eq!(d.resources.len(), TEXTURES);
        assert!(
            d.resources
                .values()
                .all(|format| *format == _NV_ENC_BUFFER_FORMAT_NV_ENC_BUFFER_FORMAT_YUV444_10BIT)
        );
    });
    with_fake(|f| {
        assert_eq!(f.allocations, TEXTURES);
        assert_eq!(f.async_copy_streams.len(), PICTURES);
        assert!(f.register_flags.is_empty() && f.map_streams.is_empty());
    });
    // A repeat of the same picture is neither converted nor copied again.
    let still = picture(&gpu, 1)?;
    encoder.encode_gpu(&still, false, 20_000)?;
    encoder.session.drain_within(COMPLETION_TIMEOUT)?;
    encoder.set_repeat(true);
    encoder.encode_gpu(&still, false, 20_000)?;
    assert_eq!(counts.converted.load(Ordering::SeqCst), PICTURES + 1);
    assert_eq!(count("import"), TEXTURES);
    assert_eq!(count("wait_sem"), PICTURES + 1);
    // One picture is still with NVENC.
    assert!(!encoder.session.pending.is_empty());
    drop(encoder);
    assert_eq!(counts.dropped.load(Ordering::SeqCst), 1);
    assert_eq!(count("destroy_sem"), TEXTURES);
    assert_eq!(count("unmap"), TEXTURES);
    assert_eq!(count("destroy"), TEXTURES);
    assert_gone(0);
    Ok(())
}

#[test]
fn a_failure_anywhere_goes_on_in_the_usual_way_with_that_very_picture() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::warp_for_test()?;
    let stages = [
        "convert",
        "import",
        "map",
        "level",
        "describe",
        "shape",
        "import_sem",
        "wait_sem",
        "copy",
    ];
    for stage in stages {
        // Import stages only run on a texture's first use; per-frame stages also run on refresh.
        let attempts: &[usize] = match stage {
            "convert" | "wait_sem" | "copy" => &[0, 1, TEXTURES],
            _ => &[0, 1],
        };
        for &fails_at in attempts {
            let what = format!("{stage} at {fails_at}");
            let in_convert = (stage == "convert").then_some(fails_at);
            let (mut encoder, warnings, counts) = with_stand_in(&gpu, in_convert)?;
            let encoded = run(&mut encoder, &gpu, |at| {
                if at == fails_at && in_convert.is_none() {
                    if stage == "copy" {
                        with_fake(|f| f.refuse = "imported_copy");
                    } else {
                        external::refuse(stage);
                    }
                } else {
                    external::refuse("");
                    with_fake(|f| f.refuse = "");
                }
            })?;
            external::refuse("");
            with_fake(|f| f.refuse = "");
            assert_eq!(encoded, PICTURES, "{what}");
            assert_eq!(counts.converted.load(Ordering::SeqCst), fails_at + 1);
            assert!(!encoder.converts_on_compute() && encoder.compute_fell_back());
            let said = messages(&warnings);
            assert_eq!(said.len(), 1, "{what}: {said:?}");
            assert!(said[0].contains("The stream goes on."));
            wait_dropped(&counts);
            // Only textures of the usual conversion are left with NVENC.
            let ours = 0x700..0x700 + TEXTURES;
            let slots = &encoder.session.slots;
            assert!(slots.iter().all(|slot| !ours.contains(&slot.input.key)));
            with_fake(|f| assert_eq!(f.map_streams.len(), PICTURES - fails_at, "{what}"));
            drop(encoder);
            assert_gone(0);
        }
    }
    Ok(())
}

#[test]
fn a_copy_that_does_not_end_keeps_its_memory_and_asks_for_a_new_encoder() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::warp_for_test()?;
    for fails_at in [0, TEXTURES] {
        let (mut encoder, warnings, counts) = with_stand_in(&gpu, None)?;
        let result = run(&mut encoder, &gpu, |at| {
            if at == fails_at {
                external::refuse("drain");
                with_fake(|f| f.refuse = "imported_copy");
            } else {
                external::refuse("");
                with_fake(|f| f.refuse = "");
            }
        });
        external::refuse("");
        with_fake(|f| f.refuse = "");
        let error = result.unwrap_err();
        assert!(cuda::compute::still_running(&error), "{error:#}");
        // The next encoder of this stream keeps the usual conversion.
        assert!(encoder.compute_fell_back());
        assert_eq!(messages(&warnings).len(), 1);
        drop(encoder);
        assert_gone(1);
        assert_eq!(counts.dropped.load(Ordering::SeqCst), 0);
    }
    Ok(())
}

#[test]
fn a_picture_that_cannot_be_shared_is_converted_in_the_usual_way() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::warp_for_test()?;
    let (mut encoder, warnings, counts) = with_stand_in(&gpu, None)?;
    let mut image = picture(&gpu, 1)?;
    image.texture = crate::capture::GpuPool::default()
        .acquire_texture(
            &gpu,
            64,
            64,
            windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        )?
        .context("no texture")?;
    encoder.encode_gpu(&image, true, 20_000)?;
    assert_eq!(counts.converted.load(Ordering::SeqCst), 0);
    assert!(messages(&warnings)[0].contains(NOT_SHARED));
    assert!(!encoder.converts_on_compute());
    drop(encoder);
    assert_gone(0);
    Ok(())
}

#[test]
fn an_encoder_that_cannot_prepare_it_opens_all_the_same() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::warp_for_test()?;
    let (mut encoder, warnings) = encoder(&gpu)?;
    // Three planes of this height fit no texture.
    let height = std::mem::replace(&mut encoder.session.stream.height, 8192);
    encoder.convert_beside(&Config::default(), true);
    encoder.session.stream.height = height;
    assert!(!encoder.converts_on_compute() && encoder.compute_fell_back());
    assert_eq!(messages(&warnings).len(), 1);
    assert_eq!(run(&mut encoder, &gpu, |_| ())?, PICTURES);
    drop(encoder);
    assert_gone(0);
    Ok(())
}

#[test]
fn d3d12_device_loss_propagates_without_sticky_fallback() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::warp_for_test()?;
    let (mut encoder, warnings) = encoder(&gpu)?;
    let counts = Arc::new(Counts::default());
    encoder.beside_for_test(Box::new(StandIn {
        counts: counts.clone(),
        fails_at: Some(0),
        device_lost: true,
    }))?;
    let error = encoder
        .encode_gpu(&picture(&gpu, 0)?, true, 20_000)
        .err()
        .context("expected D3D12 device loss to fail encode_gpu")?;
    assert!(
        crate::device_loss::DeviceLost::from_error(&error).is_some(),
        "{error:#}"
    );
    assert!(encoder.converts_on_compute());
    assert!(!encoder.compute_fell_back());
    assert!(messages(&warnings).is_empty());
    drop(encoder);
    assert_eq!(counts.dropped.load(Ordering::SeqCst), 1);
    assert_gone(0);
    Ok(())
}

#[test]
fn nvencs_own_refusal_fails_as_in_the_usual_way() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::warp_for_test()?;
    let (mut encoder, warnings, _) = with_stand_in(&gpu, None)?;
    state(|d| d.reject_submit = true);
    assert!(
        encoder
            .encode_gpu(&picture(&gpu, 1)?, true, 20_000)
            .is_err()
    );
    assert_eq!(messages(&warnings).len(), 1);
    state(|d| d.reject_submit = false);
    drop(encoder);
    assert_gone(0);
    Ok(())
}

#[test]
fn memory_that_nvenc_still_reads_is_not_written() -> Result<()> {
    reset();
    cuda::tests::reset();
    external::refuse("");
    external::set_semaphores(true);
    let context = fake_context(true);
    let mut session = opt_tests::open_cuda(&stream(), context.clone())?;
    let importer = Importer::new(&context)?;
    let slot = session.imported_slot(&importer, 0x700, external::shared())?;
    session.submit_frame(slot, None, true, Instant::now(), None, true)?;
    let error = session
        .imported_slot(&importer, 0x700, external::shared())
        .unwrap_err();
    assert!(error.to_string().contains("still in flight"), "{error:#}");
    assert_eq!(count("import"), 1);
    assert_eq!(count("wait_sem"), 1);
    session.drain_within(COMPLETION_TIMEOUT)?;
    assert_eq!(session.poll()?.len(), 1);
    let again = session.imported_slot(&importer, 0x700, external::shared_with_fence(8))?;
    assert_eq!((again, count("import"), count("wait_sem")), (slot, 1, 2));
    assert!(
        session
            .imported_slot(&importer, 0, external::shared())
            .is_err()
    );
    // Neither the memory nor the context goes while a session that will not end may use them.
    state(|d| d.destroy_status = Some(_NVENCSTATUS_NV_ENC_ERR_GENERIC));
    assert!(!session.close());
    drop(session);
    assert_eq!(count("free"), 0);
    assert_eq!(count("destroy"), 0);
    Ok(())
}

#[test]
fn async_burst_drains_oldest_before_exhausting_target_pool() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::warp_for_test()?;
    let (mut encoder, warnings, counts) = with_stand_in(&gpu, None)?;
    // Force `nvEncLockBitstream` to report busy on non-blocking collects so pending frames
    // accumulate until `try_beside`'s bounded overlap drain waits for the oldest frame.
    let limit = encoder.tuning.d3d12_max_in_flight();
    let mut encoded = 0;
    for at in 0..12 {
        state(|d| d.lock_busy = 2);
        encoded += encoder
            .encode_gpu(&picture(&gpu, at)?, at == 0, 20_000)?
            .len();
        assert!(
            encoder.session.pending.len() <= limit,
            "frame {at}: pending {} exceeded overlap limit {limit}",
            encoder.session.pending.len()
        );
    }
    state(|d| d.lock_busy = 0);
    encoder.session.drain_within(COMPLETION_TIMEOUT)?;
    encoded += encoder.poll()?.len();
    assert_eq!(encoded, 12);
    assert_eq!(counts.converted.load(Ordering::SeqCst), 12);
    assert!(encoder.converts_on_compute(), "{:?}", messages(&warnings));
    assert!(!encoder.compute_fell_back());
    drop(encoder);
    assert_gone(0);
    Ok(())
}

mod linear;

#[test]
#[ignore = "NVIDIA only, isolated GPU with CUDA external memory and HEVC 10-bit 4:4:4 NVENC"]
fn nvidia_only_compute_planes_reach_nvenc_unchanged() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::new("")?;
    anyhow::ensure!(gpu.vendor == 0x10de, "requires an NVIDIA card");
    let on = Config::parse(&format!("{SETTING} = true\n"))?;
    let sdr_config = Negotiated {
        width: 326,
        height: 180,
        csc_mode: 2,
        ..stream()
    };
    let make_sdr = |phase: usize| -> Result<GpuImage> {
        let bytes = (0..326 * 180 * 4)
            .map(|at| ((at * 7 / 5) + phase * 37) as u8)
            .collect();
        GpuImage::upload_settled(
            &gpu,
            &Image {
                width: 326,
                height: 180,
                stride: 326 * 4,
                bytes,
                captured: Instant::now(),
                pixel: Pixel::Bgra8,
            },
        )
    };
    let make_hdr = || -> Result<GpuImage> {
        let mut bytes = Vec::with_capacity(326 * 180 * 8);
        for y in 0..180u32 {
            for x in 0..326u32 {
                for ch in [x % 256, y, (x + 3 * y) % 256] {
                    bytes.extend(((ch * 0x4a40 / 255) as u16).to_le_bytes());
                }
                bytes.extend(0x3c00u16.to_le_bytes());
            }
        }
        GpuImage::upload_settled(
            &gpu,
            &Image {
                width: 326,
                height: 180,
                stride: 326 * 8,
                bytes,
                captured: Instant::now(),
                pixel: Pixel::RgbaF16,
            },
        )
    };
    let image = make_sdr(0)?;
    let image_second = make_sdr(1)?;
    let recorded = Arc::new(RecordedWarnings::default());
    let warnings: Arc<dyn WarningSink> = recorded.clone();
    for linear in [false, true] {
        let encoder = Encoder::new_device_reported(&sdr_config, gpu.clone(), &on, &warnings)?;
        let luminance = encoder.luminance;
        let importer = Importer::new(encoder.session.cuda.as_ref().context("no CUDA session")?)?;

        // Verify SDR first frame + cached-mapping second frame reuse on the same pooled D3D12 texture.
        let mut planes = Planes::new(&gpu, &on, 326, 180, 1, linear)?;
        let source = (image.width, image.height, image.pixel);
        let mut reference = crate::gpu_color::Converter::new(&gpu, &sdr_config, source)?;
        reference.set_luminance(luminance);
        let expected0 = crate::gpu_color::readback(&gpu, reference.convert(&image)?.as_ref())?;
        let converted0 = planes.convert(&Picture {
            image: &image,
            config: &sdr_config,
            luminance,
            overlay: None,
        })?;
        let imported = importer.input(converted0.shared.clone(), 326, 180)?;
        if linear {
            assert_eq!(imported.pitch, 768);
            importer.refresh(&imported, converted0.shared)?;
        }
        assert!(
            imported.uses_semaphore(),
            "expected CUDA D3D12 fence semaphore import to succeed on NVIDIA L4"
        );
        let samples0 = external::readback(&imported)?;
        assert_eq!(samples0.len(), expected0.len());
        assert!(
            samples0
                .iter()
                .zip(expected0)
                .all(|(one, other)| *one == other << 6),
            "SDR frame 0 samples differed from D3D11 reference"
        );
        drop(converted0.texture);
        let expected1 =
            crate::gpu_color::readback(&gpu, reference.convert(&image_second)?.as_ref())?;
        let converted1 = planes.convert(&Picture {
            image: &image_second,
            config: &sdr_config,
            luminance,
            overlay: None,
        })?;
        assert_eq!(converted1.key, converted0.key);
        importer.refresh(&imported, converted1.shared)?;
        let samples1 = external::readback(&imported)?;
        assert_eq!(samples1.len(), expected1.len());
        assert!(
            samples1
                .iter()
                .zip(expected1)
                .all(|(one, other)| *one == other << 6),
            "SDR frame 1 cached-mapping refresh differed from D3D11 reference"
        );
        drop(imported);
        drop(converted1.texture);
        drop(planes);

        // Verify HDR (RgbaF16 -> PQ 10-bit 4:4:4) bit-exact match as well.
        let hdr_config = Negotiated {
            hdr: true,
            sdr_10bit: false,
            ..sdr_config.clone()
        };
        let hdr_image = make_hdr()?;
        let mut hdr_ref = crate::gpu_color::Converter::new(
            &gpu,
            &hdr_config,
            (hdr_image.width, hdr_image.height, hdr_image.pixel),
        )?;
        hdr_ref.set_luminance(luminance);
        let hdr_expected = crate::gpu_color::readback(&gpu, hdr_ref.convert(&hdr_image)?.as_ref())?;
        let mut hdr_planes = Planes::new(&gpu, &on, 326, 180, 1, linear)?;
        let hdr_converted = hdr_planes.convert(&Picture {
            image: &hdr_image,
            config: &hdr_config,
            luminance,
            overlay: None,
        })?;
        let hdr_imported = importer.input(hdr_converted.shared.clone(), 326, 180)?;
        if linear {
            importer.refresh(&hdr_imported, hdr_converted.shared)?;
        }
        assert!(
            hdr_imported.uses_semaphore(),
            "expected HDR CUDA D3D12 fence semaphore import to succeed on NVIDIA L4"
        );
        let hdr_samples = external::readback(&hdr_imported)?;
        assert_eq!(hdr_samples.len(), hdr_expected.len());
        assert!(
            hdr_samples
                .iter()
                .zip(hdr_expected)
                .all(|(one, other)| *one == other << 6),
            "HDR samples differed from D3D11 reference"
        );
        drop(hdr_imported);
        drop(hdr_converted.texture);
        drop(hdr_planes);

        eprintln!("bit-exact SDR, cached SDR and HDR passed, linear={linear}");
    }
    let full = Negotiated {
        width: 3840,
        height: 2160,
        ..sdr_config
    };
    let upload = |phase: u8| {
        GpuImage::upload_settled(
            &gpu,
            &Image {
                width: full.width,
                height: full.height,
                stride: 3840 * 4,
                bytes: (0..3840 * 2160 * 4)
                    .map(|i| ((i * 7 / 5) as u8).wrapping_add(phase))
                    .collect(),
                captured: Instant::now(),
                pixel: Pixel::Bgra8,
            },
        )
    };
    let images = [upload(0)?, upload(37)?];
    for linear in [false, true] {
        let mut encoder = Encoder::new_device_reported(&full, gpu.clone(), &on, &warnings)?;
        let targets = encoder.tuning.d3d12_max_in_flight() + 2;
        encoder.beside_for_test(Box::new(Planes::new(
            &gpu, &on, 3840, 2160, targets, linear,
        )?))?;
        for pictures in [12, 120] {
            let start = Instant::now();
            let mut frames = 0;
            for at in 0..pictures {
                let mut frame = images[at % 2].clone();
                frame.desktop_updated = true;
                frames += encoder
                    .encode_gpu(&frame, at == 0 && pictures == 12, 20_000)?
                    .len();
            }
            encoder.session.drain_within(COMPLETION_TIMEOUT)?;
            frames += encoder.poll()?.len();
            let elapsed = start.elapsed();
            assert_eq!(frames, pictures);
            assert!(encoder.converts_on_compute(), "{:?}", messages(&recorded));
            assert!(!encoder.session.slots.is_empty());
            assert!(
                encoder.session.slots.iter().all(|slot| slot
                    .input
                    .cuda
                    .as_ref()
                    .is_some_and(|input| input.linear() == linear && input.uses_semaphore())),
                "unexpected input fallback: {:?}",
                messages(&recorded)
            );
            eprintln!(
                "4K SDR linear={linear} frames={frames} conversion+encode including drain {:.3} ms/frame",
                elapsed.as_secs_f64() * 1000.0 / frames as f64
            );
        }
    }
    Ok(())
}
