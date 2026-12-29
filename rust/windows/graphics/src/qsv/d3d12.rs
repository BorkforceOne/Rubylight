//! Quick Sync's pictures converted on the D3D12 compute queue, if a person asks for it
//! (`quicksync_d3d12_conversion`).
//!
//! The converter writes directly into a texture shared between D3D12 and D3D11 when the driver
//! accepts UAV access on shared NV12/P010, or copies its two planes into that shared texture on a
//! second command list otherwise. Quick Sync's D3D11 device then copies the visible part into the
//! runtime's padded input. Encoding is synchronous, so the encode thread waits for each step here
//! rather than putting a fence wait into the queue the capture and other streams use, or into the
//! D3D11 device: a step that never ends then holds up nobody else, and the same picture is
//! converted in the usual way.
//!
//! [`Beside`] is the encoder's side of it. It gets the queue, shaders and textures ready on a
//! thread of its own, because an Intel driver can take seconds to translate a shader. Until then,
//! and for good after any failure, pictures are converted on the graphics queue.

use crate::capture::{Device, GpuImage};
use crate::compute::{Access, Compute, Converter, RetainedWork, wait_fence_until};
use anyhow::{Context, Result};
use butterpollo_config::config::Config;
use butterpollo_media_policy::{WarningSink, quick_sync, rtsp::Negotiated};
use std::{
    mem::ManuallyDrop,
    sync::{
        Arc,
        mpsc::{Receiver, TryRecvError, sync_channel},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::Graphics::{
        Direct3D11::{
            D3D11_BOX, ID3D11Device1, ID3D11Device5, ID3D11DeviceContext4, ID3D11Fence,
            ID3D11Multithread, ID3D11Texture2D,
        },
        Direct3D12::{
            D3D12_COMMAND_LIST_TYPE_COMPUTE, D3D12_TEXTURE_COPY_LOCATION,
            D3D12_TEXTURE_COPY_LOCATION_0, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            ID3D12CommandAllocator, ID3D12Fence, ID3D12GraphicsCommandList, ID3D12Resource,
        },
        Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_FORMAT_P010},
    },
    core::Interface,
};

/// How long one picture may take before it is converted in the usual way.
const LIMIT: Duration = Duration::from_millis(500);

/// What a conversion needs besides its destination.
pub(super) struct Picture<'a> {
    pub image: &'a GpuImage,
    pub config: &'a Negotiated,
    pub luminance: [f32; 2],
    pub overlay: Option<&'a crate::overlay::Overlay>,
}

/// [`Path`], or a test's stand-in. After an error it is only dropped.
pub(super) trait Convert: Send {
    /// Puts `picture` into `destination`, a texture of Quick Sync's D3D11 device. D3D11 work that
    /// follows finds it there.
    fn convert(&mut self, picture: &Picture<'_>, destination: &ID3D11Texture2D) -> Result<()>;

    /// Whether conversion writes directly into the shared texture without an intermediate D3D12 copy.
    fn is_direct(&self) -> bool {
        false
    }
}

/// [`Path::open`], or a test's stand-in. Runs on a thread of its own.
pub(super) type Make = fn(&Device, &Negotiated, &Negotiated) -> Result<Box<dyn Convert>>;

enum State {
    Idle,
    Preparing(Receiver<Result<Box<dyn Convert>>>),
    Ready(Box<dyn Convert>),
}

pub(super) struct Beside {
    choice: quick_sync::Beside,
    state: State,
    pub(super) make: Make,
    warnings: Option<Arc<dyn WarningSink>>,
    /// Whether the last picture that was converted came from here.
    made_last: bool,
}

impl Beside {
    pub(super) fn off() -> Self {
        Self {
            choice: Default::default(),
            state: State::Idle,
            make: Path::open,
            warnings: None,
            made_last: false,
        }
    }

    pub(super) fn new(tuning: &Config, allowed: bool, warnings: &Arc<dyn WarningSink>) -> Self {
        Self {
            choice: quick_sync::Beside::new(tuning, allowed),
            state: State::Idle,
            make: Path::open,
            warnings: Some(warnings.clone()),
            made_last: false,
        }
    }

    #[cfg(test)]
    pub(super) fn with(make: Make, warnings: &Arc<dyn WarningSink>) -> Self {
        let tuning = Config::parse(&format!("{} = true\n", quick_sync::SETTING)).unwrap();
        Self {
            make,
            ..Self::new(&tuning, true, warnings)
        }
    }

    pub(super) fn wanted(&self) -> bool {
        self.choice.wanted()
    }

    pub(super) fn fell_back(&self) -> bool {
        self.choice.fell_back()
    }

    pub(super) fn made_last(&self) -> bool {
        self.made_last
    }

    /// Whether `image` can be converted here now. The first call has everything made ready.
    pub(super) fn ready(
        &mut self,
        gpu: &Device,
        config: &Negotiated,
        coded: &Negotiated,
        image: &GpuImage,
        on_card: bool,
    ) -> bool {
        self.made_last = false;
        if !self.wanted() {
            return false;
        }
        let shared = crate::compute::shareable(&image.texture);
        if let Some(why) = self.choice.refusal(on_card, shared) {
            self.stop(why);
            return false;
        }
        match &self.state {
            State::Ready(_) => return true,
            State::Idle => {
                let (send, made) = sync_channel(1);
                let (make, gpu) = (self.make, gpu.clone());
                let (config, coded) = (config.clone(), coded.clone());
                let started = crate::capture::ahead::on_the_side("quick-sync-compute", move || {
                    // Nobody is there to take it once the encoder has gone or given up.
                    let _ = send.try_send(make(&gpu, &config, &coded));
                });
                match started {
                    Ok(()) => self.state = State::Preparing(made),
                    Err(error) => self.stop(&format!("no thread to prepare it on: {error}")),
                }
            }
            State::Preparing(made) => match made.try_recv() {
                Ok(Ok(path)) => {
                    tracing::info!(
                        width = coded.width,
                        height = coded.height,
                        ten_bit = coded.ten_bit(),
                        direct = path.is_direct(),
                        "Intel Quick Sync's pictures are converted on the D3D12 compute queue from now on"
                    );
                    self.state = State::Ready(path);
                    return true;
                }
                Ok(Err(error)) => self.stop(&format!("{error:#}")),
                Err(TryRecvError::Disconnected) => self.stop("its preparation broke off"),
                Err(TryRecvError::Empty) => {}
            },
        }
        false
    }

    /// Whether `picture` is in `destination` now. If not, this was the last try.
    pub(super) fn convert(&mut self, picture: &Picture<'_>, destination: &ID3D11Texture2D) -> bool {
        let State::Ready(path) = &mut self.state else {
            return false;
        };
        let converted = path.convert(picture, destination);
        if let Err(error) = converted {
            self.stop(&format!("{error:#}"));
            return false;
        }
        self.made_last = true;
        true
    }

    /// Ends it for this encoder and tells the person why.
    pub(super) fn stop(&mut self, reason: &str) {
        self.made_last = false;
        let state = std::mem::replace(&mut self.state, State::Idle);
        if let State::Ready(path) = state {
            // It may wait for work that hangs, which must not hold up the next picture. Without a
            // thread it goes here, and that wait has its limit.
            let _ = crate::capture::ahead::on_the_side("quick-sync-compute-end", move || {
                drop(path);
            });
        }
        if let Some(message) = self.choice.stop(reason) {
            tracing::warn!(
                error = %reason,
                "Intel Quick Sync's compute conversion stopped; this encoder goes on with D3D11 conversion"
            );
            if let Some(warnings) = &self.warnings {
                warnings.set("encoder_conversion", &message);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn wait_until_prepared(&mut self) {
        let State::Preparing(made) = &self.state else {
            return;
        };
        let (send, next) = sync_channel(1);
        match made.recv_timeout(Duration::from_secs(60)) {
            Ok(result) => send.send(result).unwrap(),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => drop(send),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                panic!("quick-sync-compute preparation did not finish in time");
            }
        }
        self.state = State::Preparing(next);
    }
}

/// Serializes D3D11 context work with capture and conversion on the same device.
struct ContextLock<'a>(&'a ID3D11Multithread);

impl<'a> ContextLock<'a> {
    fn enter(lock: &'a ID3D11Multithread) -> Self {
        // SAFETY: the interface is live, and Drop leaves once.
        unsafe { lock.Enter() };
        Self(lock)
    }
}

impl Drop for ContextLock<'_> {
    fn drop(&mut self) {
        // SAFETY: `enter` entered on this live interface.
        unsafe { self.0.Leave() };
    }
}

enum Output {
    /// Converter writes directly into the shared D3D12/D3D11 texture (zero intermediate copy).
    Direct { target: ID3D12Resource },
    /// Fallback when the driver refuses UAV access on shared NV12/P010: copy from `Converter`'s
    /// internal target into `target` on a second compute command list.
    // Drop `list` before `allocator`.
    Staged {
        list: ID3D12GraphicsCommandList,
        allocator: ID3D12CommandAllocator,
        target: ID3D12Resource,
    },
}

pub(super) struct Path {
    // Keep child D3D12 objects before `compute` so they release before their owning device wrapper.
    output: Output,
    width: u32,
    height: u32,
    /// The last Quick Sync input texture queued as the destination of a D3D11 copy out of
    /// `shared`, retained across teardown until `read` confirms that copy completed.
    last_destination: Option<ID3D11Texture2D>,
    /// The texture both devices share, as D3D11 reads it.
    shared: ID3D11Texture2D,
    /// Signalled by D3D11 after each copy out of `shared`, and by nobody else.
    read: (ID3D12Fence, ID3D11Fence),
    /// The value of the last such copy whose `Signal` succeeded.
    reads: u64,
    /// Fence value for a D3D11 copy that has been queued onto `context` whose `Signal` has not
    /// yet succeeded. Kept so teardown retains `shared` and `last_destination` even when `Signal`
    /// fails.
    pending_copy: Option<u64>,
    context: ID3D11DeviceContext4,
    lock: ID3D11Multithread,
    converter: Converter,
    compute: Arc<Compute>,
}
// SAFETY: the D3D12 objects are free-threaded, the D3D11 device is multithread-protected and its
// context used only under `lock`, and any staging allocator/list are used only through `&mut self`.
unsafe impl Send for Path {}

impl Path {
    pub(super) fn open(
        gpu: &Device,
        config: &Negotiated,
        coded: &Negotiated,
    ) -> Result<Box<dyn Convert>> {
        Ok(Box::new(Self::new(gpu, config, coded)?))
    }

    pub(super) fn new(gpu: &Device, config: &Negotiated, coded: &Negotiated) -> Result<Self> {
        Self::new_with_direct(gpu, config, coded, true)
    }

    #[cfg(test)]
    pub(super) fn open_staged(
        gpu: &Device,
        config: &Negotiated,
        coded: &Negotiated,
    ) -> Result<Box<dyn Convert>> {
        Ok(Box::new(Self::new_with_direct(gpu, config, coded, false)?))
    }

    fn new_with_direct(
        gpu: &Device,
        config: &Negotiated,
        coded: &Negotiated,
        allow_direct: bool,
    ) -> Result<Self> {
        let compute = Compute::for_device(&gpu.device).context("opening the compute queue")?;
        let mut converter = if config.chroma_packing != 0 {
            Converter::new_packed(compute.clone(), coded.width, coded.height, coded.ten_bit())
                .context("preparing the compute conversion for packed 4:4:4")?
        } else {
            Converter::new(compute.clone(), coded.width, coded.height, coded.ten_bit())
                .context("preparing the compute conversion")?
        };
        converter
            .prepare_menu()
            .context("preparing the couch menu on the compute queue")?;
        let format = if coded.ten_bit() {
            DXGI_FORMAT_P010
        } else {
            DXGI_FORMAT_NV12
        };
        let device: ID3D11Device1 = gpu.device.cast()?;
        let (shared, output) = if allow_direct {
            match compute.share_texture_uav(
                &device,
                coded.width,
                coded.height,
                format,
                Access::Simultaneous,
            ) {
                Ok((shared, target, _)) => match converter.set_external_target(target.clone()) {
                    Ok(()) => (shared, Output::Direct { target }),
                    Err(error) => {
                        tracing::info!(
                            %error,
                            "Quick Sync direct shared UAV target registration failed; falling back to staged copy"
                        );
                        Self::make_staged(&compute, &mut converter, &device, coded, format)?
                    }
                },
                Err(error) => {
                    tracing::info!(
                        %error,
                        "driver refused shared UAV NV12/P010 texture for Quick Sync; falling back to staged copy"
                    );
                    Self::make_staged(&compute, &mut converter, &device, coded, format)?
                }
            }
        } else {
            Self::make_staged(&compute, &mut converter, &device, coded, format)?
        };
        let device: ID3D11Device5 = gpu.device.cast()?;
        let (read, read11, _) = compute
            .share_fence(&device)
            .context("sharing a fence with Quick Sync")?;
        Ok(Self {
            output,
            width: coded.width,
            height: coded.height,
            last_destination: None,
            shared,
            read: (read, read11),
            reads: 0,
            pending_copy: None,
            context: gpu.context.cast()?,
            lock: gpu.context.cast()?,
            converter,
            compute,
        })
    }

    fn make_staged(
        compute: &Compute,
        converter: &mut Converter,
        device: &ID3D11Device1,
        coded: &Negotiated,
        format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
    ) -> Result<(ID3D11Texture2D, Output)> {
        converter
            .prepare_yuv()
            .context("making the compute conversion's textures")?;
        // Both devices have the texture open, so its handle can go.
        let (shared, _) = compute
            .share_texture(
                device,
                coded.width,
                coded.height,
                format,
                Access::Simultaneous,
            )
            .context("sharing a converted picture with Quick Sync")?;
        let target = compute.open(&shared);
        compute.forget(&shared);
        // SAFETY: both objects are made on the live device, the list with the allocator beside it.
        // It is closed before anything is recorded.
        let (allocator, list) = unsafe {
            let kind = D3D12_COMMAND_LIST_TYPE_COMPUTE;
            let allocator: ID3D12CommandAllocator = compute.device.CreateCommandAllocator(kind)?;
            let list: ID3D12GraphicsCommandList = compute
                .device
                .CreateCommandList(0, kind, &allocator, None)?;
            list.Close()?;
            (allocator, list)
        };
        Ok((
            shared,
            Output::Staged {
                list,
                allocator,
                target: target.context("opening the shared picture on the compute queue")?,
            },
        ))
    }

    #[cfg(test)]
    pub(super) fn is_direct(&self) -> bool {
        matches!(self.output, Output::Direct { .. })
    }

    #[cfg(test)]
    pub(super) fn read_fence(&self) -> ID3D12Fence {
        self.read.0.clone()
    }

    #[cfg(test)]
    pub(super) fn reads(&self) -> u64 {
        self.reads
    }

    #[cfg(test)]
    pub(super) fn set_reads_for_test(&mut self, reads: u64) {
        self.reads = reads;
    }

    #[cfg(test)]
    pub(super) fn has_last_destination(&self) -> bool {
        self.last_destination.is_some()
    }

    #[cfg(test)]
    pub(super) fn compute(&self) -> Arc<Compute> {
        self.compute.clone()
    }
}

impl Convert for Path {
    fn is_direct(&self) -> bool {
        matches!(self.output, Output::Direct { .. })
    }

    fn convert(&mut self, picture: &Picture<'_>, destination: &ID3D11Texture2D) -> Result<()> {
        anyhow::ensure!(
            self.pending_copy.is_none(),
            "previous Quick Sync D3D11 copy has no confirmed completion signal"
        );
        if self.reads > 0 {
            // Passed long ago, unless the encoder failed with the last picture.
            wait_fence_until(&self.read.0, self.reads, Instant::now() + LIMIT)
                .context("waiting for Quick Sync to take the last picture")?;
        }
        let image = picture.image;
        let source = self
            .compute
            .open(&image.texture)
            .context("opening the captured picture on the compute queue")?;
        let pointer = image
            .cursor
            .as_ref()
            .map(|cursor| self.converter.pointer(cursor))
            .transpose()
            .context("preparing the pointer on the compute queue")?;
        self.converter.values =
            crate::gpu_color::frame_constants(picture.config, image, picture.luminance);
        self.converter.set_overlay(picture.overlay);
        let format = crate::compute::format(image.pixel);
        let converted = self
            .converter
            .convert(&source, format, pointer.as_ref(), image)
            .context("converting on the compute queue")?;
        match &self.output {
            Output::Direct { .. } => {
                // Converter wrote directly into `shared` and transitioned it back to COMMON.
                // Fresh post-submit GPU wait budget so CPU setup never triggers a spurious timeout.
                wait_fence_until(&converted.fence, converted.value, Instant::now() + LIMIT)
                    .context("waiting for the compute conversion")?;
                // Drop `converted` before returning so target 0's `Arc` count returns to 1 for the
                // next picture.
                drop(converted);
            }
            Output::Staged {
                list,
                allocator,
                target,
            } => {
                // SAFETY: the last picture's copy was over before D3D11 read it, and that was
                // waited for. Both textures have the coded size and format. The conversion ends in
                // COMMON, where the shared texture always is.
                unsafe {
                    allocator.Reset()?;
                    list.Reset(allocator, None)?;
                    copy_planes(list, &converted.texture, target);
                    list.Close()?;
                }
                let copied = self
                    .compute
                    .execute(list)
                    .context("copying the converted picture")?;
                // Fresh post-submit GPU wait budget so CPU setup never triggers a spurious timeout.
                wait_fence_until(&self.compute.fence, copied, Instant::now() + LIMIT)
                    .context("waiting for the compute conversion")?;
            }
        }

        let visible = D3D11_BOX {
            right: self.width,
            bottom: self.height,
            back: 1,
            ..Default::default()
        };
        let next = self.reads + 1;
        // Track the outstanding copy and destination before queuing `CopySubresourceRegion` so
        // teardown still retains `shared` and `destination` if `Signal` fails.
        self.last_destination = Some(destination.clone());
        self.pending_copy = Some(next);
        let signalled = {
            let _locked = ContextLock::enter(&self.lock);
            // SAFETY: both textures belong to this device and have the same format, the box lies
            // in both, and the lock is held. D3D12 is done with the shared texture.
            unsafe {
                self.context.CopySubresourceRegion(
                    destination,
                    0,
                    0,
                    0,
                    0,
                    &self.shared,
                    0,
                    Some(&visible),
                );
                let signalled = self.context.Signal(&self.read.1, next);
                self.context.Flush();
                signalled
            }
        };
        signalled.context("handing the converted picture to Quick Sync")?;
        self.reads = next;
        self.pending_copy = None;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReadFenceTeardown {
    None,
    Wait(u64),
    Unsignaled { prior: u64 },
}

/// Decides how teardown waits on Quick Sync's D3D11 read fence. An unsignaled queued copy
/// retries `Signal` once; if that still fails, teardown retains resources until device removal
/// (while still waiting on any prior signaled copy).
fn teardown_read_fence(
    reads: u64,
    pending_copy: Option<u64>,
    retry_signal_ok: bool,
) -> ReadFenceTeardown {
    match pending_copy {
        Some(pending) if retry_signal_ok => ReadFenceTeardown::Wait(pending),
        Some(_) => ReadFenceTeardown::Unsignaled { prior: reads },
        None if reads > 0 => ReadFenceTeardown::Wait(reads),
        None => ReadFenceTeardown::None,
    }
}

impl Drop for Path {
    fn drop(&mut self) {
        // Keep both D3D12 and D3D11 interop objects, the shared texture, and the last copied
        // destination surface alive until both the compute queue tail and the D3D11 read fence
        // complete (or the device is lost). Because `read.0` is an external wait, an unfinished
        // D3D11 copy retains these resources without falsely retiring a healthy compute queue.
        let mut work = RetainedWork::new(&self.compute, &self.compute.queue);
        let prior_reads = self.reads;
        let pending_copy = self.pending_copy;
        let retry_signal_ok = pending_copy.is_some_and(|pending| {
            let _locked = ContextLock::enter(&self.lock);
            // SAFETY: `context` and `read.1` are live on this device and the context lock is held.
            let ok = unsafe {
                let signalled = self.context.Signal(&self.read.1, pending);
                self.context.Flush();
                signalled.is_ok()
            };
            if ok {
                self.reads = pending;
                self.pending_copy = None;
            }
            ok
        });
        match teardown_read_fence(prior_reads, pending_copy, retry_signal_ok) {
            ReadFenceTeardown::None => {}
            ReadFenceTeardown::Wait(value) => {
                work.waits.push((self.read.0.clone(), value));
            }
            ReadFenceTeardown::Unsignaled { prior } => {
                if prior > 0 {
                    work.waits.push((self.read.0.clone(), prior));
                }
                work.unsignaled_external = true;
            }
        }
        match &self.output {
            Output::Direct { target } => {
                work.keep(target);
            }
            Output::Staged {
                allocator,
                list,
                target,
            } => {
                work.keep(allocator);
                work.keep(list);
                work.keep(target);
            }
        }
        work.keep(&self.shared);
        work.keep(&self.read.0);
        work.keep(&self.read.1);
        work.keep(&self.context);
        if let Some(destination) = &self.last_destination {
            work.keep(destination);
        }
        work.finish(&self.compute);
    }
}

/// Copies luma and chroma, each a subresource of its own.
///
/// # Safety
/// Both are NV12 or P010 textures of the same size with one mip and slice, in a state that allows
/// the copy, and live until the list has run.
unsafe fn copy_planes(
    list: &ID3D12GraphicsCommandList,
    source: &ID3D12Resource,
    target: &ID3D12Resource,
) {
    for plane in 0..2 {
        let location = |resource: &ID3D12Resource| D3D12_TEXTURE_COPY_LOCATION {
            pResource: ManuallyDrop::new(Some(resource.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
                SubresourceIndex: plane,
            },
        };
        let (from, to) = (location(source), location(target));
        // SAFETY: the caller checked both textures.
        unsafe { list.CopyTextureRegion(&to, 0, 0, 0, &from, None) };
        drop(ManuallyDrop::into_inner(from.pResource));
        drop(ManuallyDrop::into_inner(to.pResource));
    }
}

#[cfg(test)]
mod tests {
    use super::{ReadFenceTeardown, teardown_read_fence};

    #[test]
    fn teardown_retains_unsignaled_d3d11_copy_when_signal_fails() {
        assert_eq!(teardown_read_fence(0, None, false), ReadFenceTeardown::None);
        assert_eq!(
            teardown_read_fence(3, None, false),
            ReadFenceTeardown::Wait(3)
        );
        // Signal failed during convert, recovered by retry in Drop: wait for the pending value.
        assert_eq!(
            teardown_read_fence(0, Some(1), true),
            ReadFenceTeardown::Wait(1)
        );
        assert_eq!(
            teardown_read_fence(3, Some(4), true),
            ReadFenceTeardown::Wait(4)
        );
        // Signal failed in both convert and Drop: keep resources until device removal,
        // without dropping the prior signaled fence wait.
        assert_eq!(
            teardown_read_fence(0, Some(1), false),
            ReadFenceTeardown::Unsignaled { prior: 0 }
        );
        assert_eq!(
            teardown_read_fence(3, Some(4), false),
            ReadFenceTeardown::Unsignaled { prior: 3 }
        );
    }
}
