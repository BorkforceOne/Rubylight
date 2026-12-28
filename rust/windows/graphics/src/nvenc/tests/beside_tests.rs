//! Native 10-bit 4:4:4 converted on the compute queue: off by default, and every way back to the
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
            shared: external::SHARED,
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
            bytes: vec![40 * shade as u8; 64 * 64 * 4],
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
    for asked in [None, Some(""), Some("nvenc_cuda_444_compute = false\n")] {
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
    // Memory and registration once for each texture, a copy for each picture.
    assert_eq!(encoder.session.slots.len(), TEXTURES);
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
    assert_eq!(count("import"), PICTURES + 1);
    // One picture is still with NVENC.
    assert!(!encoder.session.pending.is_empty());
    drop(encoder);
    assert_eq!(counts.dropped.load(Ordering::SeqCst), 1);
    assert_gone(0);
    Ok(())
}

#[test]
fn a_failure_anywhere_goes_on_in_the_usual_way_with_that_very_picture() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::warp_for_test()?;
    let stages = [
        "convert", "import", "map", "level", "describe", "shape", "sync", "unmap", "destroy",
    ];
    for stage in stages {
        // At the first picture, at one with new memory, and at one that refreshes.
        for fails_at in [0, 1, TEXTURES] {
            let what = format!("{stage} at {fails_at}");
            let in_convert = (stage == "convert").then_some(fails_at);
            let (mut encoder, warnings, counts) = with_stand_in(&gpu, in_convert)?;
            let encoded = run(&mut encoder, &gpu, |at| {
                if at == fails_at && in_convert.is_none() {
                    external::refuse(stage);
                }
            })?;
            external::refuse("");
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
            external::refuse(if at == fails_at { "drain" } else { "" });
        });
        external::refuse("");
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
    encoder.convert_beside(&Config::parse(&format!("{SETTING} = true\n"))?, true);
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
    let context = fake_context(true);
    let mut session = opt_tests::open_cuda(&stream(), context.clone())?;
    let importer = Importer::new(&context)?;
    let slot = session.imported_slot(&importer, 0x700, external::SHARED)?;
    session.submit_frame(slot, None, true, Instant::now(), None, true)?;
    let error = session
        .imported_slot(&importer, 0x700, external::SHARED)
        .unwrap_err();
    assert!(error.to_string().contains("still in flight"), "{error:#}");
    assert_eq!(count("import"), 1);
    session.drain_within(COMPLETION_TIMEOUT)?;
    assert_eq!(session.poll()?.len(), 1);
    let again = session.imported_slot(&importer, 0x700, external::SHARED)?;
    assert_eq!((again, count("import")), (slot, 2));
    assert!(
        session
            .imported_slot(&importer, 0, external::SHARED)
            .is_err()
    );
    // Neither the memory nor the context goes while a session that will not end may use them.
    state(|d| d.destroy_status = Some(_NVENCSTATUS_NV_ENC_ERR_GENERIC));
    assert!(!session.close());
    drop(session);
    assert_eq!(count("free"), 0);
    Ok(())
}

#[test]
#[ignore = "NVIDIA only, isolated GPU with CUDA external memory and HEVC 10-bit 4:4:4 NVENC"]
fn nvidia_only_compute_planes_reach_nvenc_unchanged() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::new("")?;
    anyhow::ensure!(gpu.vendor == 0x10de, "requires an NVIDIA card");
    let on = Config::parse(&format!("{SETTING} = true\n"))?;
    let config = Negotiated {
        width: 326,
        height: 180,
        csc_mode: 2,
        ..stream()
    };
    let bytes = (0..326 * 180 * 4).map(|at| (at * 7 / 5) as u8).collect();
    let image = GpuImage::upload_settled(
        &gpu,
        &Image {
            width: 326,
            height: 180,
            stride: 326 * 4,
            bytes,
            captured: Instant::now(),
            pixel: Pixel::Bgra8,
        },
    )?;
    let recorded = Arc::new(RecordedWarnings::default());
    let warnings: Arc<dyn WarningSink> = recorded.clone();
    let mut encoder = Encoder::new_device_reported(&config, gpu.clone(), &on, &warnings)?;
    encoder.convert_beside(&on, true);
    let luminance = encoder.luminance;
    let source = (image.width, image.height, image.pixel);
    let mut reference = crate::gpu_color::Converter::new(&gpu, &config, source)?;
    reference.set_luminance(luminance);
    let expected = crate::gpu_color::readback(&gpu, reference.convert(&image)?.as_ref())?;
    let converted = Planes::new(&gpu, &on, 326, 180, 4)?.convert(&Picture {
        image: &image,
        config: &config,
        luminance,
        overlay: None,
    })?;
    let importer = Importer::new(encoder.session.cuda.as_ref().context("no CUDA session")?)?;
    let samples = external::readback(&importer.input(converted.shared, 326, 180)?)?;
    assert_eq!(samples.len(), expected.len());
    assert!(
        samples
            .iter()
            .zip(expected)
            .all(|(one, other)| *one == other << 6)
    );
    let mut frames = 0;
    for at in 0..30 {
        let mut image = image.clone();
        image.desktop_updated = true;
        frames += encoder.encode_gpu(&image, at == 0, 20_000)?.len();
    }
    encoder.session.drain_within(COMPLETION_TIMEOUT)?;
    frames += encoder.poll()?.len();
    assert_eq!(frames, 30);
    assert!(encoder.converts_on_compute(), "{:?}", messages(&recorded));
    Ok(())
}
