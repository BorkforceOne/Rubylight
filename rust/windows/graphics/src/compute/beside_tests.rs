//! How the captures' hand-backs treat a reader on a queue beside theirs.
use super::*;
use crate::capture::{ComGuard, Device, GpuImage, Image, Pixel};

struct Queues {
    _com: ComGuard,
    gpu: Device,
    capture: Arc<Compute>,
    beside: Arc<Compute>,
}
impl Queues {
    fn new() -> Result<Self> {
        let _com = ComGuard::new()?;
        let gpu = Device::new("")?;
        let shared = Compute::for_device(&gpu.device)?;
        // SAFETY: Reads the live device.
        let capture = Compute::new(unsafe { shared.device.GetAdapterLuid() })?;
        let beside = Compute::beside(&capture)?;
        Ok(Self {
            _com,
            gpu,
            capture,
            beside,
        })
    }
    fn picture(&self, value: u8) -> Result<GpuImage> {
        GpuImage::upload_settled(
            &self.gpu,
            &Image {
                width: 16,
                height: 16,
                stride: 64,
                pixel: Pixel::Bgra8,
                bytes: vec![value; 16 * 64],
                captured: std::time::Instant::now(),
            },
        )
    }
}
fn reached(fence: &ID3D12Fence) -> u64 {
    // SAFETY: Reads the live fence.
    unsafe { fence.GetCompletedValue() }
}

#[test]
#[ignore = "requires native D3D12"]
fn only_the_queue_beside_a_capture_reads_on_a_timeline_of_its_own() -> Result<()> {
    let q = Queues::new()?;
    assert_eq!(q.beside.priority, D3D12_COMMAND_QUEUE_PRIORITY_NORMAL.0);
    assert_eq!(q.beside.device, q.capture.device);
    assert!(Compute::beside(&q.beside).is_err());
    let reads = Arc::new(RingReads::default());
    let ready = Ready::on(&q.capture, q.capture.fence.clone(), 0)
        .with_ring_reads(&q.capture, reads.clone());
    // SAFETY: Reads the live device.
    let stranger = Compute::new(unsafe { q.capture.device.GetAdapterLuid() })?;
    assert!(ready.accepts_reader(&q.capture));
    assert!(ready.accepts_reader(&q.beside));
    assert!(!ready.accepts_reader(&stranger));
    assert!(!ready.accepts_reader(&*Compute::beside(&stranger)?));

    // Both read at once, and each is known by its own fence.
    q.capture.wait_ready(&ready)?;
    q.beside.wait_ready(&ready)?;
    let other = Compute::beside(&q.capture)?;
    q.beside.signal()?;
    let gate = Gate::before(&q.beside)?;
    let slow = q.beside.signal()?;
    let before = std::time::Instant::now();
    ready.read_by(&q.beside, slow)?;
    ready.read_by(&q.capture, q.capture.signal()?)?;
    ready.mark_compute_read();
    ready.read_by(&other, other.signal()?)?;
    assert!(before.elapsed() < std::time::Duration::from_millis(500));
    q.capture.wait(q.capture.signal()?)?;
    other.wait(other.signal()?)?;
    assert!(!reads.needs_signal(&q.capture));
    assert_eq!(reads.beside.pending(), [(q.beside.fence.clone(), slow)]);
    drop(gate);
    q.beside.wait(slow)?;
    assert!(reads.beside.pending().is_empty());
    Ok(())
}

#[test]
#[ignore = "requires native D3D12"]
fn a_pooled_copy_waits_for_a_reader_beside_without_blocking_the_capture() -> Result<()> {
    let q = Queues::new()?;
    let mut handoff = Handoff::new(q.capture.clone(), &q.gpu)?;
    let (target, first, second) = (q.picture(0)?, q.picture(40)?, q.picture(90)?);
    let ready = handoff.copy(&target.texture, &first.texture, None)?;
    q.beside.wait_ready(&ready)?;
    let gate = Gate::before(&q.beside)?;
    ready.read_by(&q.beside, q.beside.signal()?)?;
    let before = std::time::Instant::now();
    let again = handoff.copy(&target.texture, &second.texture, None)?;
    assert!(before.elapsed() < std::time::Duration::from_millis(500));
    std::thread::sleep(std::time::Duration::from_millis(50));
    assert!(
        reached(&again.fence) < again.value,
        "written while still read"
    );
    // The conversion queue does not take part.
    q.capture.wait(q.capture.signal()?)?;
    drop(gate);
    again.wait()?;
    assert_eq!(target.readback(&mut None)?.bytes, [90; 16 * 64]);
    Ok(())
}

#[test]
#[ignore = "requires native D3D12"]
fn a_keyed_texture_goes_back_after_a_reader_beside() -> Result<()> {
    use windows::Win32::Graphics::Direct3D11::*;
    let q = Queues::new()?;
    let mut texture = None;
    // SAFETY: A plain keyed-mutex texture on the live device, and its own handle closed once.
    let (texture, mutex, handle) = unsafe {
        q.gpu.device.CreateTexture2D(
            &D3D11_TEXTURE2D_DESC {
                Width: 16,
                Height: 16,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
                MiscFlags: (D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0
                    | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0) as u32,
                ..Default::default()
            },
            None,
            Some(&mut texture),
        )?;
        let texture: ID3D11Texture2D = texture.context("no texture")?;
        let handle = texture.cast::<IDXGIResource1>()?.CreateSharedHandle(
            None,
            DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0,
            None,
        )?;
        let mutex: IDXGIKeyedMutex = texture.cast()?;
        (texture, mutex, handle)
    };
    let mut returns = Returns::new(q.capture.clone(), &q.gpu)?;
    let imported = returns.import(&texture, handle);
    // SAFETY: The handle is this test's and no longer used.
    unsafe { CloseHandle(handle)? };
    imported?;
    // The handle exists already, so only the capture's queue can find the texture.
    assert_eq!(q.beside.open(&texture)?, q.capture.open(&texture)?);
    for early in [false, true] {
        // SAFETY: Takes the free mutex on the device that owns it.
        unsafe { mutex.AcquireSync(0, 1000)? };
        let (ready, reads) = returns.acquired()?;
        q.beside.wait_ready(&ready)?;
        let gate = early.then(|| Gate::before(&q.beside)).transpose()?;
        let read = q.beside.signal()?;
        ready.read_by(&q.beside, read)?;
        if !early {
            q.beside.wait(read)?;
        }
        let before = std::time::Instant::now();
        returns.hand_back(&mutex, 0, &reads)?;
        assert!(before.elapsed() < std::time::Duration::from_millis(500));
        let drained = returns.value;
        if early {
            std::thread::sleep(std::time::Duration::from_millis(50));
            assert!(reached(&returns.drained.0) < drained);
        }
        drop(gate);
        wait_fence(&returns.drained.0, drained)?;
    }
    assert!(!q.capture.is_stuck());
    Ok(())
}
