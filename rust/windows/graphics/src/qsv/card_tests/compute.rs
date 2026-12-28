//! Quick Sync's pictures converted on the compute queue: off by default, and every way back to the
//! usual conversion. Most tests put a stand-in in the place of the D3D12 work, which leaves the
//! decisions. The ones that need a graphics card run the real one.

use super::*;
use crate::compute::Compute;
use butterpollo_media_policy::{RecordedWarnings, WarningSink, quick_sync};
use d3d12::{Beside, Convert, Make, Picture};
use std::sync::atomic::{AtomicUsize, Ordering};
use windows::Win32::Graphics::{
    Direct3D11::ID3D11Texture2D,
    Direct3D12::{D3D12_FENCE_FLAG_NONE, ID3D12Fence},
};

const PICTURES: u32 = 4;

/// Converts as the usual way does, and refuses the picture `fails_at` counts down to.
struct StandIn {
    gpu: Device,
    fails_at: Option<u32>,
    dropped: Option<&'static AtomicUsize>,
}

impl Convert for StandIn {
    fn convert(&mut self, picture: &Picture<'_>, destination: &ID3D11Texture2D) -> Result<()> {
        match &mut self.fails_at {
            Some(0) => bail!("the stand-in lost the picture"),
            Some(left) => *left -= 1,
            None => {}
        }
        let image = picture.image;
        let source = (image.width, image.height, image.pixel);
        let mut converter = crate::gpu_color::Converter::new(&self.gpu, picture.config, source)?;
        converter.set_luminance(picture.luminance);
        converter.set_overlay(picture.overlay);
        converter.convert_and_copy(image, destination)
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        if let Some(dropped) = self.dropped {
            dropped.fetch_add(1, Ordering::SeqCst);
        }
    }
}

fn stand_in(gpu: &Device, fails_at: Option<u32>) -> Result<Box<dyn Convert>> {
    Ok(Box::new(StandIn {
        gpu: gpu.clone(),
        fails_at,
        dropped: None,
    }))
}

fn works(gpu: &Device, _: &Negotiated, _: &Negotiated) -> Result<Box<dyn Convert>> {
    stand_in(gpu, None)
}
fn fails_at_once(gpu: &Device, _: &Negotiated, _: &Negotiated) -> Result<Box<dyn Convert>> {
    stand_in(gpu, Some(0))
}
fn fails_later(gpu: &Device, _: &Negotiated, _: &Negotiated) -> Result<Box<dyn Convert>> {
    stand_in(gpu, Some(1))
}
fn is_refused(_: &Device, _: &Negotiated, _: &Negotiated) -> Result<Box<dyn Convert>> {
    bail!("the stand-in found no compute queue")
}
fn breaks_off(_: &Device, _: &Negotiated, _: &Negotiated) -> Result<Box<dyn Convert>> {
    panic!("the stand-in's thread ends")
}
static CALLS_WHILE_OFF: AtomicUsize = AtomicUsize::new(0);
fn counts(gpu: &Device, _: &Negotiated, _: &Negotiated) -> Result<Box<dyn Convert>> {
    CALLS_WHILE_OFF.fetch_add(1, Ordering::SeqCst);
    stand_in(gpu, None)
}

/// What a stream of [`PICTURES`] came to.
struct Run {
    seen: Vec<Seen>,
    keyframes: Vec<bool>,
    /// Which pictures were converted beside the game.
    beside: Vec<bool>,
    opened: Vec<Memory>,
    warnings: Vec<String>,
    wanted: bool,
    fell_back: bool,
}

fn run(gpu: &Device, mode: Mode, make: Option<Make>) -> Result<Run> {
    run_with(gpu, mode, make, |_, _| Ok(()))
}

fn run_with(
    gpu: &Device,
    mode: Mode,
    make: Option<Make>,
    change: impl Fn(u32, &mut GpuImage) -> Result<()>,
) -> Result<Run> {
    behave(mode, Api::Vpl);
    let recorded = Arc::new(RecordedWarnings::default());
    let warnings: Arc<dyn WarningSink> = recorded.clone();
    let mut encoder = encoder(gpu, &stream(1, false))?;
    if let Some(make) = make {
        encoder.beside = Beside::with(make, &warnings);
    }
    let (mut keyframes, mut beside) = (Vec::new(), Vec::new());
    for phase in 0..PICTURES {
        let mut image = picture(gpu, phase)?;
        change(phase, &mut image)?;
        keyframes.push(encode(&mut encoder, &image)?.idr);
        beside.push(encoder.beside.made_last());
        encoder.beside.wait_until_prepared();
    }
    let warnings = recorded.snapshot().into_iter().map(|warning| {
        assert_eq!(warning.code, "encoder_conversion");
        warning.message
    });
    Ok(Run {
        warnings: warnings.collect(),
        wanted: encoder.converts_on_compute(),
        fell_back: encoder.compute_fell_back(),
        seen: seen(),
        keyframes,
        beside,
        opened: opened(),
    })
}

fn same_pictures(one: &[Seen], other: &[Seen]) -> bool {
    one.len() == other.len()
        && one
            .iter()
            .zip(other)
            .all(|(one, other)| cropped(one) == cropped(other))
}

#[test]
fn off_is_the_usual_conversion_and_prepares_nothing() -> Result<()> {
    let gpu = intel(&Device::warp_for_test()?, "beside off");
    let before = run(&gpu, Mode::Plain, None)?;
    behave(Mode::Plain, Api::Vpl);
    let recorded = Arc::new(RecordedWarnings::default());
    let warnings: Arc<dyn WarningSink> = recorded.clone();
    for (tuning, allowed) in [
        (Config::default(), true),
        (
            Config::parse(&format!("{} = false\n", quick_sync::SETTING))?,
            true,
        ),
        (
            Config::parse(&format!("{} = true\n", quick_sync::SETTING))?,
            false,
        ),
    ] {
        let mut encoder = encoder(&gpu, &stream(1, false))?;
        encoder.beside = Beside::new(&tuning, allowed, &warnings);
        encoder.beside.make = counts;
        for phase in 0..PICTURES {
            assert_eq!(
                encode(&mut encoder, &picture(&gpu, phase)?)?.idr,
                phase == 0
            );
            assert!(encoder.converter.is_some() && !encoder.beside.made_last());
        }
        assert!(!encoder.converts_on_compute());
        assert!(!encoder.compute_fell_back());
        assert!(same_pictures(&seen(), &before.seen));
    }
    assert_eq!(CALLS_WHILE_OFF.load(Ordering::SeqCst), 0);
    assert!(recorded.snapshot().is_empty());
    Ok(())
}

#[test]
fn the_first_picture_does_not_wait_for_it() -> Result<()> {
    let gpu = intel(&Device::warp_for_test()?, "beside on");
    let usual = run(&gpu, Mode::Plain, None)?;
    let on = run(&gpu, Mode::Plain, Some(works))?;
    assert_eq!(on.beside, [false, true, true, true]);
    assert_eq!(on.keyframes, [true, false, false, false]);
    assert_eq!(on.opened, [Memory::Card]);
    assert!(on.warnings.is_empty() && on.wanted && !on.fell_back);
    assert!(same_pictures(&on.seen, &usual.seen));
    Ok(())
}

#[test]
fn every_failure_goes_on_in_the_usual_way_and_says_why() -> Result<()> {
    let gpu = intel(&Device::warp_for_test()?, "beside fails");
    let usual = run(&gpu, Mode::Plain, None)?;
    for (make, beside, why) in [
        (is_refused as Make, [false; 4], "found no compute queue"),
        (breaks_off, [false; 4], "preparation broke off"),
        (fails_at_once, [false; 4], "lost the picture"),
        (fails_later, [false, true, false, false], "lost the picture"),
    ] {
        let run = run(&gpu, Mode::Plain, Some(make))?;
        assert_eq!(run.beside, beside, "{why}");
        // The same encoder, and the picture that failed is there too.
        assert_eq!(run.opened, [Memory::Card], "{why}");
        assert_eq!(run.keyframes, [true, false, false, false], "{why}");
        assert!(same_pictures(&run.seen, &usual.seen), "{why}");
        assert_eq!(run.warnings.len(), 1, "{why}: {:?}", run.warnings);
        assert!(run.warnings[0].contains(why), "{:?}", run.warnings);
        assert!(!run.wanted && run.fell_back, "{why}");
    }
    Ok(())
}

#[test]
fn an_encoder_that_fails_tries_the_usual_conversion_before_main_memory() -> Result<()> {
    let gpu = intel(&Device::warp_for_test()?, "beside encoder fails");
    let usual = run(&gpu, Mode::Plain, None)?;
    let run = run(&gpu, Mode::CardLater, Some(works))?;
    assert_eq!(run.beside, [false, true, false, false]);
    assert_eq!(run.keyframes, [true, false, true, false]);
    assert_eq!(run.opened, [Memory::Card, Memory::Card]);
    assert!(run.seen.iter().all(|seen| seen.memory == Memory::Card));
    assert!(same_pictures(&run.seen, &usual.seen));
    assert_eq!(run.warnings.len(), 1);
    assert!(run.warnings[0].contains("MFX_ERR_DEVICE_FAILED"));
    assert!(!run.wanted && run.fell_back);
    let kind = kind(&gpu, &config::coded_config(&stream(1, false))?);
    assert_eq!(refused(&kind), None);
    assert!(!failed_keeping(&kind));
    Ok(())
}

#[test]
fn pictures_in_main_memory_and_unshared_ones_are_not_tried() -> Result<()> {
    let gpu = intel(&Device::warp_for_test()?, "beside main memory");
    let run_main = run(&gpu, Mode::CardAtQuery, Some(works))?;
    assert_eq!(run_main.beside, [false; 4]);
    assert_eq!(run_main.warnings.len(), 1);
    assert!(run_main.warnings[0].contains(quick_sync::MAIN_MEMORY));
    assert!(!run_main.wanted && run_main.fell_back);

    let gpu = intel(&Device::warp_for_test()?, "beside unshared");
    let usual = run(&gpu, Mode::Plain, None)?;
    let run = run_with(&gpu, Mode::Plain, Some(works), |phase, image| {
        if phase == 2 {
            image.texture = Arc::new(unshared(&gpu, &image.texture)?);
        }
        Ok(())
    })?;
    assert_eq!(run.beside, [false, true, false, false]);
    assert!(same_pictures(&run.seen, &usual.seen));
    assert_eq!(run.warnings.len(), 1);
    assert!(run.warnings[0].contains(quick_sync::NOT_SHARED));
    assert!(!run.wanted && run.fell_back);
    Ok(())
}

/// A copy of `texture` that no other device can open.
fn unshared(gpu: &Device, texture: &ID3D11Texture2D) -> Result<ID3D11Texture2D> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    let mut copy = None;
    // SAFETY: a live texture and device; the out-pointers are live for the calls.
    unsafe {
        texture.GetDesc(&mut desc);
        desc.MiscFlags = 0;
        gpu.device.CreateTexture2D(&desc, None, Some(&mut copy))?;
        let copy = copy.context("no texture")?;
        gpu.context.CopyResource(&copy, texture);
        Ok(copy)
    }
}

#[test]
fn a_still_picture_is_not_converted_again_and_a_failure_forgets_it() -> Result<()> {
    let gpu = intel(&Device::warp_for_test()?, "beside still");
    behave(Mode::Plain, Api::Vpl);
    let warnings: Arc<dyn WarningSink> = Arc::new(RecordedWarnings::default());
    let mut encoder = encoder(&gpu, &stream(1, false))?;
    encoder.beside = Beside::with(fails_later, &warnings);
    encode(&mut encoder, &picture(&gpu, 0)?)?;
    encoder.beside.wait_until_prepared();
    let still = picture(&gpu, 1)?;
    encode(&mut encoder, &still)?;
    assert!(encoder.beside.made_last());
    encoder.set_repeat(true);
    // The stand-in would fail if it were asked again.
    encode(&mut encoder, &still)?;
    assert!(encoder.converts_on_compute());
    encoder.set_repeat(false);
    encode(&mut encoder, &picture(&gpu, 2)?)?;
    assert!(!encoder.converts_on_compute());
    encode(&mut encoder, &still)?;
    let read = seen();
    assert!(read[1] == read[2] && cropped(&read[4]) == cropped(&read[1]));
    Ok(())
}

static DROPPED: AtomicUsize = AtomicUsize::new(0);
fn slow(gpu: &Device, _: &Negotiated, _: &Negotiated) -> Result<Box<dyn Convert>> {
    std::thread::sleep(Duration::from_millis(500));
    Ok(Box::new(StandIn {
        gpu: gpu.clone(),
        fails_at: None,
        dropped: Some(&DROPPED),
    }))
}

#[test]
fn an_encoder_can_go_while_it_is_prepared_and_while_it_is_in_use() -> Result<()> {
    let gpu = intel(&Device::warp_for_test()?, "beside teardown");
    let warnings: Arc<dyn WarningSink> = Arc::new(RecordedWarnings::default());
    for (prepared, gone) in [(false, 1), (true, 2)] {
        behave(Mode::HoldsInput, Api::Vpl);
        let mut encoder = encoder(&gpu, &stream(1, false))?;
        encoder.beside = Beside::with(slow, &warnings);
        encode(&mut encoder, &picture(&gpu, 0)?)?;
        if prepared {
            encoder.beside.wait_until_prepared();
            encode(&mut encoder, &picture(&gpu, 1)?)?;
            assert!(encoder.beside.made_last());
        }
        let began = Instant::now();
        drop(encoder);
        assert!(prepared || began.elapsed() < Duration::from_millis(400));
        let deadline = Instant::now() + Duration::from_secs(10);
        while DROPPED.load(Ordering::SeqCst) < gone {
            assert!(Instant::now() < deadline, "the conversion is left over");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    Ok(())
}

/// The real conversion, against the usual one with the same shader.
#[test]
#[ignore = "requires D3D12 compute and NV12 and P010 textures shared with D3D11"]
fn gpu_compute_conversion_matches_the_usual_one() -> Result<()> {
    let _com = ComGuard::new()?;
    let device = Device::new("")?;
    let gpu = intel(&device, "beside gpu");
    let recorded = Arc::new(RecordedWarnings::default());
    let warnings: Arc<dyn WarningSink> = recorded.clone();
    let packed = |chroma_packing, hdr| Negotiated {
        width: 640,
        height: 360,
        chroma_packing,
        ..stream(1, hdr)
    };
    for config in [
        stream(1, false),
        stream(1, true),
        packed(1, false),
        packed(1, true),
    ] {
        let case = format!(
            "{}x{} packing {} hdr {}",
            config.width, config.height, config.chroma_packing, config.hdr
        );
        let mut ways = Vec::new();
        for mode in [
            None,
            Some(d3d12::Path::open as d3d12::Make),
            Some(d3d12::Path::open_staged as d3d12::Make),
        ] {
            // Inputs stay locked for two pictures, so that they take turns.
            behave(Mode::HoldsInput, Api::Vpl);
            let mut encoder = encoder(&gpu, &config)?;
            // Only opening asks for an Intel card. Its small shader rounds in other places.
            encoder.gpu.vendor = 0;
            if let Some(make) = mode {
                encoder.beside = Beside::with(make, &warnings);
                assert!(!encoder.beside.ready(
                    &encoder.gpu,
                    &encoder.config,
                    &encoder.coded,
                    &picture(&gpu, 0)?,
                    true
                ));
                encoder.beside.wait_until_prepared();
            }
            for phase in 0..6 {
                if phase == 4 {
                    encoder.overlay = Some(crate::overlay::Overlay::new(
                        1,
                        [32, 16],
                        [64, 32],
                        2,
                        vec![200; 32 * 16 * 4].into(),
                    ));
                }
                encode(&mut encoder, &picture(&gpu, phase)?)?;
                assert_eq!(
                    encoder.beside.made_last(),
                    mode.is_some(),
                    "{case}: {phase}"
                );
            }
            ways.push(seen());
        }
        for (way_index, beside_way) in ways[1..].iter().enumerate() {
            for (phase, (usual, beside)) in ways[0].iter().zip(beside_way).enumerate() {
                assert!(
                    cropped(beside).1,
                    "{case} way {way_index}: {phase}: the padding is black"
                );
                assert!(
                    usual.bytes == beside.bytes,
                    "{case} way {way_index}: {phase}: they differ"
                );
            }
        }
    }
    // Verify `Path::new` selects direct shared UAV output on this GPU for both NV12 and P010
    // (zero staging copy), and `set_external_target` rejects mismatches without poisoning fallback.
    for hdr in [false, true] {
        let sample_cfg = stream(1, hdr);
        let direct_path = d3d12::Path::new(&gpu, &sample_cfg, &sample_cfg)?;
        assert!(
            direct_path.is_direct(),
            "expected direct shared UAV output on this GPU (hdr={hdr})"
        );
        drop(direct_path);
    }
    let compute = Compute::for_device(&gpu.device)?;
    let d3d11_1: windows::Win32::Graphics::Direct3D11::ID3D11Device1 = gpu.device.cast()?;
    let (_wrong_d3d11, wrong_d3d12, _wrong_handle) = compute.share_texture_uav(
        &d3d11_1,
        128,
        64,
        windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12,
        crate::compute::Access::Simultaneous,
    )?;
    let mut converter = crate::compute::Converter::new(compute.clone(), 64, 64, false)?;
    assert!(
        converter.set_external_target(wrong_d3d12.clone()).is_err(),
        "mismatched dimensions must be rejected"
    );
    // Rejection must leave `Converter` clean so staged `prepare_yuv()` succeeds, and a second
    // registration after `prepare_yuv()` must be rejected.
    converter.prepare_yuv()?;
    let (_right_d3d11, right_d3d12, _right_handle) = compute.share_texture_uav(
        &d3d11_1,
        64,
        64,
        windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12,
        crate::compute::Access::Simultaneous,
    )?;
    assert!(
        converter.set_external_target(right_d3d12).is_err(),
        "external target registration after prepare_yuv must be rejected"
    );
    assert!(recorded.snapshot().is_empty(), "{:?}", recorded.snapshot());
    Ok(())
}

/// Signals `fence` to `value` on drop so an early `?` or panic never leaves a shared GPU
/// queue or retained-work fence blocked for the rest of the test process.
struct ReleaseGate {
    fence: ID3D12Fence,
    value: u64,
}

impl ReleaseGate {
    fn release(&self) {
        // SAFETY: the fence is live; signalling `value` is idempotent.
        let _ = unsafe { self.fence.Signal(self.value) };
    }
}

impl Drop for ReleaseGate {
    fn drop(&mut self) {
        self.release();
    }
}

/// A compute queue that stands still costs one late picture, never the stream.
#[test]
#[ignore = "requires D3D12 compute and NV12 textures shared with D3D11; holds up the compute queue"]
fn gpu_a_compute_queue_that_hangs_leaves_the_stream_running() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = intel(&Device::new("")?, "beside hangs");
    behave(Mode::Plain, Api::Vpl);
    let recorded = Arc::new(RecordedWarnings::default());
    let warnings: Arc<dyn WarningSink> = recorded.clone();
    let mut encoder = encoder(&gpu, &stream(1, false))?;
    encoder.beside = Beside::with(d3d12::Path::open, &warnings);
    encode(&mut encoder, &picture(&gpu, 0)?)?;
    encoder.beside.wait_until_prepared();
    encode(&mut encoder, &picture(&gpu, 1)?)?;
    assert!(encoder.beside.made_last());

    let compute = Compute::for_device(&gpu.device)?;
    // SAFETY: the fence and queue belong to one live device, and `ReleaseGate` signals it on
    // every exit path.
    let gate_fence: ID3D12Fence = unsafe {
        let gate = compute.device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
        compute.queue.Wait(&gate, 1)?;
        gate
    };
    let gate = ReleaseGate {
        fence: gate_fence,
        value: 1,
    };
    let began = Instant::now();
    let encoded = encode(&mut encoder, &picture(&gpu, 2)?);
    let took = began.elapsed();
    let after = encode(&mut encoder, &picture(&gpu, 3)?);
    let encoded_after = began.elapsed() - took;
    gate.release();
    assert!(!encoded?.idr && !after?.idr);
    assert!(took < Duration::from_millis(1_500), "{took:?}");
    assert!(
        encoded_after < Duration::from_millis(400),
        "{encoded_after:?}"
    );
    assert!(recorded.snapshot()[0].message.contains("did not finish"));
    assert!(!encoder.converts_on_compute() && encoder.compute_fell_back());
    assert_eq!(opened(), [Memory::Card]);
    compute.wait_idle();
    drop(encoder);
    assert!(
        crate::capture::ahead::wait_side_gone(Duration::from_secs(10), &|| false).took
            < Duration::from_secs(10)
    );
    crate::compute::drain_retained();
    assert!(Arc::ptr_eq(&compute, &Compute::for_device(&gpu.device)?));
    Ok(())
}

/// An unfinished D3D11 read fence fails `Path::convert` after its 500 ms limit without advancing
/// `reads`, and dropping `Path` retains its interop resources until that fence finishes without
/// falsely retiring the healthy compute queue.
#[test]
#[ignore = "requires D3D12 compute and NV12 textures shared with D3D11"]
fn gpu_path_read_fence_timeout_and_drop_retain_without_retiring_compute() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = intel(&Device::new("")?, "beside read fence");
    let config = stream(1, false);
    let coded = config::coded_config(&config)?;
    let mut path = d3d12::Path::new(&gpu, &config, &coded)?;
    let compute = path.compute();
    let read_fence = path.read_fence();
    let mut destination = None;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: coded.width.next_multiple_of(16),
        Height: coded.height.next_multiple_of(16),
        MipLevels: 1,
        ArraySize: 1,
        Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: windows::Win32::Graphics::Direct3D11::D3D11_USAGE_DEFAULT,
        BindFlags: windows::Win32::Graphics::Direct3D11::D3D11_BIND_RENDER_TARGET.0 as u32,
        ..Default::default()
    };
    // SAFETY: `gpu.device` is live and `desc`/`destination` outlive the call.
    unsafe {
        gpu.device
            .CreateTexture2D(&desc, None, Some(&mut destination))?;
    }
    let destination = destination.context("no NV12 destination texture")?;

    let first = picture(&gpu, 0)?;
    path.convert(
        &Picture {
            image: &first,
            config: &config,
            luminance: [100., 1.],
            overlay: None,
        },
        &destination,
    )?;
    assert_eq!(path.reads(), 1);
    assert!(path.has_last_destination());

    // Simulate an in-flight D3D11 copy whose shared fence has not yet reached 2.
    let gate = ReleaseGate {
        fence: read_fence,
        value: 2,
    };
    path.set_reads_for_test(2);
    let second = picture(&gpu, 1)?;
    let started = Instant::now();
    let error = path
        .convert(
            &Picture {
                image: &second,
                config: &config,
                luminance: [100., 1.],
                overlay: None,
            },
            &destination,
        )
        .expect_err("pending D3D11 read fence must time out");
    assert!(started.elapsed() < Duration::from_millis(1_500));
    assert!(
        format!("{error:#}").contains("waiting for Quick Sync to take the last picture"),
        "{error:#}"
    );
    assert_eq!(path.reads(), 2, "failed convert must not advance reads");

    // Dropping `Path` waits up to 2 s and retains resources for the unfinished external D3D11
    // fence without retiring the healthy D3D12 compute queue.
    let adapter = gpu.luid()?;
    crate::compute::drain_retained();
    assert_eq!(crate::compute::retained_count(adapter), 0);
    drop(path);
    assert_eq!(
        crate::compute::retained_count(adapter),
        1,
        "Path::drop must retain interop resources while the D3D11 read fence is unfinished"
    );
    let reused = Compute::for_device(&gpu.device)?;
    assert!(
        Arc::ptr_eq(&compute, &reused),
        "external D3D11 read fence must not falsely retire a healthy compute queue"
    );
    gate.release();
    crate::compute::drain_retained();
    assert_eq!(
        crate::compute::retained_count(adapter),
        0,
        "drain_retained must release Path resources once the D3D11 read fence completes"
    );
    Ok(())
}
