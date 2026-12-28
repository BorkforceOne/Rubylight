//! Compare two complete GPU routes into the same private encoder target.
//! An isolated in-process fixture cannot establish live IddCx or stream latency.

use super::*;
use crate::capture::{Device, DirectRgb, GpuImage, Image, Pixel};
use butterpollo_media_policy::rtsp::Negotiated;

#[path = "../../../../../drivers/rubylight-vdisplay/driver/src/copier/direct.rs"]
mod driver;
#[path = "direct_encode.rs"]
mod encode;
#[path = "pattern.rs"]
mod pattern;

const SAMPLES: usize = 128;

#[test]
fn direct_warmup_requires_a_shader_readable_single_surface() {
    let mut surface = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Width: 1920,
        Height: 1080,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        MipLevels: 1,
        DepthOrArraySize: 1,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        ..Default::default()
    };
    assert!(driver::Direct::shader_readable(&surface));
    surface.Flags = D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE;
    assert!(!driver::Direct::shader_readable(&surface));
    surface.Flags = D3D12_RESOURCE_FLAG_NONE;
    surface.SampleDesc.Count = 2;
    assert!(!driver::Direct::shader_readable(&surface));
    surface.SampleDesc.Count = 1;
    surface.MipLevels = 2;
    assert!(!driver::Direct::shader_readable(&surface));
}

/// Record once. The allocator and every resource outlive all replays.
fn record(
    queue: &Compute,
    allocator: &ID3D12CommandAllocator,
    commands: impl FnOnce(&ID3D12GraphicsCommandList),
) -> Result<ID3D12CommandList> {
    // SAFETY: the allocator is never reset, and only one list at a time records to it.
    unsafe {
        let list: ID3D12GraphicsCommandList =
            queue
                .device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COMPUTE, allocator, None)?;
        commands(&list);
        list.Close()?;
        Ok(list.cast()?)
    }
}

/// A copy into an ordinary texture must return it to COMMON. A simultaneous
/// texture decays at the end of ExecuteCommandLists, as in the driver.
fn copy(
    list: &ID3D12GraphicsCommandList,
    from: &ID3D12Resource,
    to: &ID3D12Resource,
    access: Access,
) {
    // SAFETY: same format and extent, both in COMMON when the list starts.
    unsafe {
        list.CopyResource(to, from);
        if access == Access::InTurns {
            let mut barriers = [transition(
                to,
                D3D12_RESOURCE_STATE_COPY_DEST,
                D3D12_RESOURCE_STATE_COMMON,
            )];
            list.ResourceBarrier(&barriers);
            drop_barriers(&mut barriers);
        }
    }
}

fn compare(gpu: &Device, queue: &Arc<Compute>, image: &GpuImage) -> Result<()> {
    let (width, height) = (image.width, image.height);
    let hdr = image.pixel == Pixel::RgbaF16;
    let format = format(image.pixel);
    let config = Negotiated {
        width,
        height,
        codec: 1,
        hdr,
        csc_mode: 2,
        ..Default::default()
    };
    let values =
        crate::gpu_color::constants(&config, (width, height, image.pixel), [203., 1.], None);
    let tag = DirectRgb::new(values).map_err(|error| anyhow::anyhow!("{error}"))?;
    let entry = crate::gpu_color::radeon_shader(&values, false).context("no fixed shader")?;
    let access = if butterpollo_media_policy::encoder_gpu::is_amd(queue.vendor_id) {
        Access::InTurns
    } else {
        Access::Simultaneous
    };
    let device11 = gpu.device.cast()?;
    let (rgb, _rgb) = queue.share_texture(&device11, width, height, format, access)?;
    let (yuv, _yuv) = queue.share_texture(
        &device11,
        width,
        height,
        DXGI_FORMAT(tag.target_format() as i32),
        Access::SimultaneousUav,
    )?;
    let (written, _w11, _w) = queue.share_fence(&gpu.device.cast()?)?;
    let (released, _r11, _r) = queue.share_fence(&gpu.device.cast()?)?;
    let ring = queue.open(&rgb)?;
    let converted = queue.open(&yuv)?;
    let upload = queue.open(&image.texture)?;
    let device = &queue.device;
    let mut surface: Option<ID3D12Resource> = None;
    let mut blank: Option<ID3D12Resource> = None;
    let mut queries = None;
    // SAFETY: plain resource descriptions on the same live device.
    unsafe {
        for out in [&mut surface, &mut blank] {
            device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES {
                    Type: D3D12_HEAP_TYPE_DEFAULT,
                    ..Default::default()
                },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
                    Alignment: 0,
                    ..upload.GetDesc()
                },
                D3D12_RESOURCE_STATE_COMMON,
                None,
                out,
            )?;
        }
        device.CreateQueryHeap(
            &D3D12_QUERY_HEAP_DESC {
                Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                Count: 2,
                NodeMask: 0,
            },
            &mut queries,
        )?;
    }
    let surface = surface.context("no synthetic render target")?;
    let blank = blank.context("no blank render target")?;
    let queries: ID3D12QueryHeap = queries.context("no GPU timestamp queries")?;
    let ticks = focus_buffer(
        device,
        D3D12_HEAP_TYPE_READBACK,
        16,
        D3D12_RESOURCE_STATE_COPY_DEST,
    )?;
    // SAFETY: live queue and device, dedicated to this comparison.
    let (allocator, hz): (ID3D12CommandAllocator, _) = unsafe {
        (
            device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COMPUTE)?,
            queue.queue.GetTimestampFrequency()?,
        )
    };
    anyhow::ensure!(hz > 0, "missing timestamp frequency");
    let seed = record(queue, &allocator, |list| {
        copy(list, &upload, &surface, Access::InTurns);
    })?;
    let clear = record(queue, &allocator, |list| {
        copy(list, &blank, &surface, Access::InTurns);
    })?;
    // The host stamps before release and after its private texture is ready.
    // Both timestamps use one clock. A CPU gate is opened only after all
    // commands are queued, so no CPU work falls in the measured interval.
    // SAFETY: two compute queues on this same device, one CPU-owned gate.
    let (producer, gate): (ID3D12CommandQueue, ID3D12Fence) = unsafe {
        (
            device.CreateCommandQueue(&queue.queue.GetDesc())?,
            device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?,
        )
    };
    let begin = record(queue, &allocator, |list| {
        // SAFETY: this timestamp pair is exclusive to a single flight.
        unsafe { list.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0) };
    })?;
    let end = record(queue, &allocator, |list| {
        // SAFETY: both timestamps have been written when Resolve runs. The readback holds both.
        unsafe {
            list.EndQuery(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 1);
            list.ResolveQueryData(&queries, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &ticks, 0);
        }
    })?;
    let prepared = driver::Pipeline::new(device, hdr, shader(entry)?)?;
    let direct = driver::Direct::new(device, tag, &prepared, 1)?;
    // SAFETY: all descriptions are queried on our live resources.
    let (source, target) = unsafe { (surface.GetDesc(), converted.GetDesc()) };
    anyhow::ensure!(direct.supports_source(&source) && direct.supports_target(&target));
    let denied = D3D12_RESOURCE_DESC {
        Flags: source.Flags | D3D12_RESOURCE_FLAG_DENY_SHADER_RESOURCE,
        ..source
    };
    anyhow::ensure!(!direct.supports_source(&denied) && !direct.supports_target(&source));
    let writes = [
        record(queue, &allocator, |list| {
            copy(list, &surface, &ring, access)
        })?,
        record(queue, &allocator, |list| {
            // SAFETY: both descriptors match, slot 0 is private, all work
            // completes before reusing this list. Textures start in COMMON.
            unsafe { direct.record(list, 0, &surface, &converted) };
        })?,
    ];
    let mut converter = Converter::new(queue.clone(), width, height, hdr)?;
    converter.values = values;
    converter.prepare_yuv()?;
    // Use the identical specialized color kernel on each route, including
    // the warmed-up Radeon path. Only the location of conversion changes.
    let root = &converter.yuv.as_ref().context("missing host pipeline")?.0;
    converter.fixed = fixed::Selection::Ready(entry, pipeline(device, root, entry)?);
    let rgb_slot = converter.slot;
    let output = converter.convert(&ring, format, None, image)?;
    output.wait()?;
    let index = converter
        .targets
        .iter()
        .position(|t| t.texture == output.texture)
        .context("missing private output")?;
    let yuv_slot = converter.slot;
    converter.record_direct(
        yuv_slot,
        index,
        D3D12_RESOURCE_STATE_COMMON,
        &converted,
        tag,
    )?;
    let reads: [ID3D12CommandList; 2] = [
        converter.slots[rgb_slot].list.cast()?,
        converter.slots[yuv_slot].list.cast()?,
    ];
    let mut sequence = 0;
    let mut frame = |arm: usize| -> Result<f64> {
        sequence += 1;
        // SAFETY: the CPU releases the gate even if enqueuing a Wait or Signal
        // fails. The GPU orders the ring write and the host read by the two
        // shared fences. No list or descriptor is reused before completion.
        unsafe {
            queue.queue.Wait(&gate, sequence)?;
            let submitted = (|| -> Result<()> {
                queue.queue.ExecuteCommandLists(&[Some(begin.clone())]);
                queue.queue.Signal(&released, sequence)?;
                producer.Wait(&released, sequence)?;
                producer.ExecuteCommandLists(&[Some(writes[arm].clone())]);
                producer.Signal(&written, sequence)?;
                queue.queue.Wait(&written, sequence)?;
                queue
                    .queue
                    .ExecuteCommandLists(&[Some(reads[arm].clone()), Some(end.clone())]);
                Ok(())
            })();
            gate.Signal(sequence)?;
            submitted?;
        }
        queue.wait(queue.signal()?)?;
        let mut mapped = std::ptr::null_mut();
        // SAFETY: both timestamps are resolved and the GPU has finished.
        let [start, finish] = unsafe {
            ticks.Map(0, None, Some(&mut mapped))?;
            let pair = *mapped.cast::<[u64; 2]>();
            ticks.Unmap(0, None);
            pair
        };
        anyhow::ensure!(finish > start, "invalid GPU timestamp pair");
        Ok((finish - start) as f64 * 1000. / hz as f64)
    };
    let mut run = || -> Result<()> {
        let mut expected = None;
        for arm in [0, 1, 1, 0] {
            // Overwrite the source, this arm's slot and the private output
            // before each leg. A missing plane must not inherit correct data.
            // SAFETY: no other work owns these resources or lists.
            unsafe { queue.queue.ExecuteCommandLists(&[Some(clear.clone())]) };
            frame(arm)?;
            let stale = readback::picture(queue, &output.texture)?;
            anyhow::ensure!(!pattern::check(
                &stale,
                width as usize,
                height as usize,
                hdr
            ));
            // SAFETY: same ownership as clear. Release follows seed on the host.
            unsafe { queue.queue.ExecuteCommandLists(&[Some(seed.clone())]) };
            let mut ms = Vec::with_capacity(SAMPLES);
            for i in 0..SAMPLES + 16 {
                let elapsed = frame(arm)?;
                if i >= 16 {
                    ms.push(elapsed);
                }
            }
            let bytes = readback::picture(queue, &output.texture)?;
            anyhow::ensure!(
                pattern::check(&bytes, width as usize, height as usize, hdr),
                "incorrect colour bars on arm {arm}"
            );
            if let Some(reference) = &expected {
                anyhow::ensure!(&bytes == reference, "YUV differs on arm {arm}");
            } else {
                expected = Some(bytes);
            }
            ms.sort_by(f64::total_cmp);
            let percentile = |p: usize| ms[(p * SAMPLES).div_ceil(100) - 1];
            let path = ["rgb", "direct"][arm];
            println!(
                "direct-ring {width}x{height} hdr={hdr} {access:?} {path} n={SAMPLES} gpu_ms p50={:.4} p95={:.4} p99={:.4}",
                percentile(50),
                percentile(95),
                percentile(99)
            );
        }
        Ok(())
    };
    let result = run();
    if result.is_err() {
        // A failed Signal may have left untracked reads on either queue.
        for lane in [&producer, &queue.queue] {
            let mut work = RetainedWork::new(queue, lane);
            work.keep(&gate);
            work.keep(&written);
            work.keep(&released);
            work.keep(&allocator);
            work.keep(&queries);
            work.keep(&direct.root);
            work.keep(&direct.pipeline);
            work.keep(&direct.heap);
            for list in [&clear, &seed, &begin, &end]
                .into_iter()
                .chain(&writes)
                .chain(&reads)
            {
                work.keep(list);
            }
            for texture in [
                &blank,
                &upload,
                &surface,
                &ring,
                &converted,
                &ticks,
                &output.texture,
            ] {
                work.keep(texture);
            }
            work.finish(queue);
        }
    }
    queue.forget(&rgb);
    queue.forget(&yuv);
    result
}

#[test]
#[ignore = "release build, isolated Windows GPU with NV12 and P010 UAVs"]
fn gpu_direct_display_ring_to_private_yuv() -> Result<()> {
    let _com = crate::capture::ComGuard::new()?;
    let gpu = Device::new("")?;
    let adapter = Compute::for_device(&gpu.device)?;
    // SAFETY: read-only query on this device. The test owns its queues.
    let queue = Compute::new(unsafe { adapter.device.GetAdapterLuid() })?;
    println!(
        "synthetic two-queue display conversion, adapter={} priority={}",
        gpu.display.adapter, queue.priority
    );
    for (width, height, hdr) in [(2560, 1440, false), (3840, 2160, false), (3840, 2160, true)] {
        let image = Image {
            width,
            height,
            pixel: if hdr { Pixel::RgbaF16 } else { Pixel::Bgra8 },
            stride: width as usize * if hdr { 8 } else { 4 },
            bytes: pattern::rgb(width as usize, height as usize, hdr),
            captured: std::time::Instant::now(),
        };
        let source = GpuImage::upload_settled(&gpu, &image)?;
        compare(&gpu, &queue, &source)?;
        queue.forget(&source.texture);
    }
    Ok(())
}
