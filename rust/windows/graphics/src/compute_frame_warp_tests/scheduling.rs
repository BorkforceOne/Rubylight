//! Frame Warp on the conversions' queue and on one beside it: whose fence holds a capture, and what
//! a slow, broken or abandoned queue does to the picture.
use super::*;

const PASS: Pass = Pass {
    thumbnail: (32, 32),
    hud: None,
};

/// A capture on a private conversion queue, released on that queue's timeline.
struct Capture {
    _com: ComGuard,
    gpu: Device,
    queue: Arc<Compute>,
    source: GpuImage,
    reads: Arc<RingReads>,
}
impl Capture {
    fn new() -> Result<Self> {
        let _com = ComGuard::new()?;
        let gpu = Device::new("")?;
        // SAFETY: Reads the live device.
        let luid = unsafe { Compute::for_device(&gpu.device)?.device.GetAdapterLuid() };
        let queue = Compute::new(luid)?;
        let mut source = settled(&gpu, &grey(64, 64, |_, _| 91))?;
        let reads = Arc::new(RingReads::default());
        source.ready =
            Some(Ready::on(&queue, queue.fence.clone(), 0).with_ring_reads(&queue, reads.clone()));
        Ok(Self {
            _com,
            gpu,
            queue,
            source,
            reads,
        })
    }
    fn beside(&self) -> Result<FrameWarpGpu> {
        FrameWarpGpu::on(Compute::beside(&self.queue)?, &self.source)
    }
    /// What the queues beside this card's conversions left unfinished.
    fn left_beside(&self) -> Option<Duration> {
        // SAFETY: Reads the live device.
        beside_unfinished_for(unsafe { self.queue.device.GetAdapterLuid() })
    }
    fn holders(&self) -> usize {
        Arc::strong_count(&self.source.texture)
    }
    /// A conversion of the capture finishes, whatever Frame Warp is doing.
    fn converts(&self) -> Result<()> {
        let mut converter = Converter::new(self.queue.clone(), 64, 64, false)?;
        let opened = self.queue.open(&self.source.texture)?;
        converter
            .convert(&opened, format(self.source.pixel), None, &self.source)?
            .wait()
    }
}

#[test]
#[ignore = "requires D3D12 compute"]
fn without_the_setting_the_passes_share_the_captures_queue_as_before() -> Result<()> {
    let _com = ComGuard::new()?;
    let gpu = Device::new("")?;
    let shared = Compute::for_device(&gpu.device)?;
    let mut source = settled(&gpu, &grey(64, 64, |_, _| 91))?;
    let reads = Arc::new(RingReads::default());
    source.ready =
        Some(Ready::on(&shared, shared.fence.clone(), 0).with_ring_reads(&shared, reads.clone()));
    let mut passes = FrameWarpGpu::for_image(&source)?;
    assert!(Arc::ptr_eq(&passes.compute, &shared));
    assert!(!passes.runs_beside());
    let gate = Gate::before(&shared)?;
    for at in 0..SLOTS as u64 {
        assert!(passes.submit(&source, &PASS, at)?.is_some());
    }
    assert!(passes.submit(&source, &PASS, 9)?.is_none());
    assert!(reads.needs_signal(&shared));
    assert!(reads.beside.pending().is_empty());
    // However long its passes take, nothing gives up on the shared queue.
    std::thread::sleep(STALLED_BESIDE + Duration::from_millis(50));
    assert!(passes.poll()?.0.is_empty());
    assert!(!shared.is_stuck());
    drop(gate);
    shared.wait(passes.last)?;
    assert_eq!(passes.poll()?.0.len(), SLOTS);
    assert!(!reads.needs_signal(&shared));
    Ok(())
}

#[test]
#[ignore = "requires D3D12 compute"]
fn a_slow_queue_beside_holds_one_capture_and_no_conversion() -> Result<()> {
    let capture = Capture::new()?;
    let mut passes = capture.beside()?;
    assert!(passes.runs_beside() && passes.can_read(&capture.source));
    let free = capture.holders();
    let gate = Gate::before(&passes.compute)?;
    assert!(passes.submit(&capture.source, &PASS, 1)?.is_some());
    assert!(passes.submit(&capture.source, &PASS, 2)?.is_none());
    assert_eq!((passes.offered, passes.skipped), (2, 1));
    assert_eq!(capture.holders(), free + 1);
    capture.converts()?;
    assert_eq!(
        capture.reads.beside.pending(),
        [(passes.compute.fence.clone(), passes.last)]
    );
    drop(gate);
    passes.compute.wait(passes.last)?;
    let (done, _) = passes.poll()?;
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].at, 1);
    assert!(done[0].luma.iter().all(|luma| luma.abs_diff(91) <= 1));
    assert_eq!(capture.holders(), free);
    assert!(capture.reads.beside.pending().is_empty());
    assert!(passes.submit(&capture.source, &PASS, 3)?.is_some());
    Ok(())
}

#[test]
#[ignore = "requires D3D12 compute"]
fn a_stalled_queue_beside_is_left_at_once_and_its_capture_returns_later() -> Result<()> {
    let capture = Capture::new()?;
    let mut passes = capture.beside()?;
    let free = capture.holders();
    let gate = Gate::before(&passes.compute)?;
    assert!(passes.submit(&capture.source, &PASS, 1)?.is_some());
    assert!(passes.poll()?.0.is_empty());
    std::thread::sleep(STALLED_BESIDE + Duration::from_millis(50));
    let error = passes.poll().err().context("a stall must be reported")?;
    assert!(format!("{error:#}").contains("500 ms"), "{error:#}");
    assert!(passes.runs_beside(), "the shared queue can take over");
    let before = Instant::now();
    assert!(passes.leave().is_err(), "it had failed");
    assert!(before.elapsed() < Duration::from_millis(250));
    assert_eq!(capture.holders(), free + 1, "still read by the card");
    // The next capture goes on beside the conversions.
    capture.converts()?;
    let mut shared = FrameWarpGpu::on(capture.queue.clone(), &capture.source)?;
    assert!(shared.submit(&capture.source, &PASS, 2)?.is_some());
    capture.queue.wait(shared.last)?;
    assert_eq!(shared.poll()?.0.len(), 1);
    assert!(!capture.queue.is_stuck());
    drop(gate);
    let deadline = Instant::now() + Duration::from_secs(2);
    while capture.holders() > free && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
        drain_retained();
    }
    assert_eq!(capture.holders(), free, "a captured picture leaked");
    Ok(())
}

#[test]
#[ignore = "requires D3D12 compute"]
fn a_broken_queue_beside_fails_alone() -> Result<()> {
    let capture = Capture::new()?;
    let mut passes = capture.beside()?;
    let free = capture.holders();
    assert!(passes.submit(&capture.source, &PASS, 1)?.is_some());
    passes.compute.wait(passes.last)?;
    // What a failed Wait or Signal does to it.
    passes.compute.retire();
    assert!(passes.submit(&capture.source, &PASS, 2).is_err());
    assert!(passes.poll().is_err());
    assert_eq!(capture.holders(), free);
    assert!(passes.runs_beside());
    assert!(passes.leave().is_err());
    assert!(!capture.queue.is_stuck());
    capture.converts()?;
    // A retired capture queue has none beside it.
    capture.queue.retire();
    assert!(Compute::beside(&capture.queue).is_err());
    Ok(())
}

#[test]
#[ignore = "requires D3D12 compute"]
fn finished_passes_leave_nothing_behind() -> Result<()> {
    let capture = Capture::new()?;
    let free = capture.holders();
    // The marker a drop used to queue finished in time only by luck, so one round proves little.
    for at in 0..64 {
        let mut passes = capture.beside()?;
        if at % 4 != 0 {
            assert!(passes.submit(&capture.source, &PASS, at)?.is_some());
            passes.compute.wait(passes.last)?;
        }
        if at % 2 == 0 {
            passes.leave()?;
        } else {
            drop(passes);
        }
        assert!(RETAINED.lock().unwrap().is_empty(), "round {at}");
        assert_eq!(capture.holders(), free);
    }
    Ok(())
}

#[test]
#[ignore = "requires D3D12 compute"]
fn passes_dropped_in_flight_are_kept_without_a_wait_and_hold_back_only_their_like() -> Result<()> {
    let capture = Capture::new()?;
    let free = capture.holders();
    let mut passes = capture.beside()?;
    let fence = Arc::downgrade(&passes.compute);
    let gate = Gate::before(&passes.compute)?;
    assert!(passes.submit(&capture.source, &PASS, 1)?.is_some());
    let before = Instant::now();
    drop(passes);
    assert!(
        before.elapsed() < Duration::from_millis(250),
        "the video thread waited"
    );
    assert!(fence.upgrade().is_none());
    assert_eq!(capture.holders(), free + 1, "still read by the card");
    assert!(capture.left_beside().is_some());
    // A second queue is made neither while the pass may still finish nor once it is overdue. Asked
    // first, because the converter and the device made below can take longer than the pass may.
    assert!(FrameWarpGpu::beside(&capture.queue, &capture.source)?.is_none());
    // The conversions go on, on a queue made now too.
    capture.converts()?;
    // SAFETY: Reads the live device.
    let luid = unsafe { capture.queue.device.GetAdapterLuid() };
    drop(Compute::new(luid)?);
    std::thread::sleep(STALLED_BESIDE + Duration::from_millis(50));
    let error = FrameWarpGpu::beside(&capture.queue, &capture.source)
        .err()
        .context("a stall must be reported")?;
    assert!(format!("{error:#}").contains("500 ms"), "{error:#}");
    assert_eq!(capture.holders(), free + 1, "a second capture was taken");
    drop(gate);
    let deadline = Instant::now() + Duration::from_secs(2);
    while capture.left_beside().is_some() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(capture.holders(), free, "a captured picture leaked");
    assert!(capture.reads.beside.pending().is_empty());
    assert!(FrameWarpGpu::beside(&capture.queue, &capture.source)?.is_some());
    Ok(())
}

#[test]
#[ignore = "requires D3D12 compute"]
fn a_stall_nobody_polled_is_reported_when_the_passes_are_left() -> Result<()> {
    let capture = Capture::new()?;
    let mut passes = capture.beside()?;
    let gate = Gate::before(&passes.compute)?;
    assert!(passes.submit(&capture.source, &PASS, 1)?.is_some());
    std::thread::sleep(STALLED_BESIDE + Duration::from_millis(50));
    let error = passes.leave().err().context("a stall must be reported")?;
    assert!(format!("{error:#}").contains("500 ms"), "{error:#}");
    drop(gate);
    // Late to be asked, but finished in time.
    let mut passes = capture.beside()?;
    assert!(passes.submit(&capture.source, &PASS, 1)?.is_some());
    std::thread::sleep(STALLED_BESIDE + Duration::from_millis(50));
    passes.leave()
}

#[test]
#[ignore = "requires D3D12 compute"]
fn a_broken_conversion_queue_is_not_the_queue_besides_fault() -> Result<()> {
    let capture = Capture::new()?;
    let mut passes = capture.beside()?;
    assert!(passes.runs_beside());
    capture.queue.retire();
    assert!(passes.submit(&capture.source, &PASS, 1).is_err());
    assert!(!passes.runs_beside());
    passes.leave()
}

/// How long the next 4K conversion takes when Frame Warp was submitted just before it, and how many
/// offers the passes take. A stream offers each picture once; `offers` above 1 only fills the queue.
/// `hz` 0 submits without a pause.
#[test]
#[ignore = "measurement; release build on an idle GPU"]
fn conversion_beside_frame_warp() -> Result<()> {
    const WARMUP: usize = 16;
    const SAMPLES: usize = 512;
    let mut capture = Capture::new()?;
    let (width, height) = (3840, 2160);
    capture.source = settled(
        &capture.gpu,
        &grey(width, height, |x, y| ((x * 7 + y * 13) % 251) as u8),
    )?;
    let opened = capture.queue.open(&capture.source.texture)?;
    let mut converter = Converter::new(capture.queue.clone(), width, height, false)?;
    let pass = Pass {
        thumbnail: (256, 144),
        hud: Some(Hud {
            grid: hud_grid(512, (width, height)).context("a grid")?,
            read: false,
            every_us: 0,
        }),
    };
    for (offers, hz) in [(1, 0), (3, 0), (1, 120), (1, 240)] {
        for beside in [false, true, true, false] {
            let mut passes = if beside {
                capture.beside()?
            } else {
                FrameWarpGpu::on(capture.queue.clone(), &capture.source)?
            };
            let mut taken = Vec::with_capacity(SAMPLES);
            for step in 0..WARMUP + SAMPLES {
                let begin = Instant::now();
                passes.poll()?;
                for offer in 0..offers {
                    passes.submit(&capture.source, &pass, (step * offers + offer) as u64)?;
                }
                let start = Instant::now();
                converter
                    .convert(&opened, format(capture.source.pixel), None, &capture.source)?
                    .wait()?;
                if step >= WARMUP {
                    taken.push(start.elapsed().as_secs_f64() * 1000.0);
                }
                if hz > 0 {
                    std::thread::sleep(
                        Duration::from_secs_f64(1.0 / f64::from(hz))
                            .saturating_sub(begin.elapsed()),
                    );
                }
            }
            taken.sort_by(f64::total_cmp);
            let p = |n: usize| taken[(n * SAMPLES).div_ceil(100) - 1];
            println!(
                "conversion_beside_frame_warp beside={beside} offers={offers} hz={hz} skipped={}/{} convert_ms p50={:.3} p95={:.3} p99={:.3}",
                passes.skipped,
                passes.offered,
                p(50),
                p(95),
                p(99)
            );
        }
    }
    Ok(())
}
