//! Native 10-bit 4:4:4 pictures converted on the D3D12 compute queue, by default
//! (`nvenc_cuda_444_compute`).
//!
//! NVENC's D3D12 interface refuses `YUV444_10BIT`, so the session is the same CUDA one either way.
//! A shared linear buffer goes straight to NVENC when accepted. Otherwise the same
//! picture uses a shared texture copied into pitched CUDA memory.

use super::*;
use crate::compute::{Compute, Converter};
use butterpollo_media_policy::nvenc_444;
use cuda::compute::{Importer, Shared, SharedFence, still_running};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows::Win32::{
    Foundation::{GENERIC_ALL, HANDLE},
    Graphics::Direct3D12::ID3D12Fence,
};

#[derive(Debug)]
pub(super) struct LinearRefused;
impl std::fmt::Display for LinearRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("NVENC shared linear 4:4:4 input unavailable")
    }
}

pub(super) struct Picture<'a> {
    pub image: &'a GpuImage,
    pub config: &'a Negotiated,
    pub luminance: [f32; 2],
    pub overlay: Option<&'a crate::overlay::Overlay>,
}

/// A queued conversion and its completion fence.
pub(super) struct Converted {
    /// Keeps the converter from writing the next picture into it. None in tests.
    pub texture: Option<Arc<ID3D12Resource>>,
    /// The same for the same texture, which lives as long as the converter.
    pub key: usize,
    /// Shared texture handle (and completion fence) kept alive for CUDA import.
    pub shared: Shared,
    /// The conversion's constants, for the HDR statistics.
    pub values: [u32; 20],
}

/// [`Planes`], or a test's stand-in. After an error it is only dropped.
pub(super) trait Convert: Send {
    fn use_array(&mut self) -> Result<()> {
        bail!("no array converter")
    }
    fn convert(&mut self, picture: &Picture<'_>) -> Result<Converted>;
}

/// A picture in the session's hands.
pub(super) struct Submitted {
    pub slot: usize,
    pub key: usize,
    pub kept: Kept,
}

#[derive(Default)]
pub(super) struct Beside {
    choice: nvenc_444::Beside,
    path: Option<(Box<dyn Convert>, Importer)>,
}

impl Beside {
    pub(super) fn wanted(&self) -> bool {
        self.choice.wanted()
    }

    /// Takes `path` into use.
    pub(super) fn start(
        &mut self,
        choice: nvenc_444::Beside,
        path: Box<dyn Convert>,
        importer: Importer,
    ) {
        self.choice = choice;
        self.path = Some((path, importer));
    }

    /// Retain the compute converter until host exit when NVENC teardown could not prove GPU work
    /// finished.
    pub(super) fn retain(&mut self) {
        if let Some(path) = self.path.take() {
            std::mem::forget(path);
        }
    }

    /// `picture` converted and queued into one of the session's inputs.
    fn input(
        &mut self,
        session: &mut Session,
        picture: &Picture<'_>,
    ) -> Result<(usize, Converted)> {
        let (path, importer) = self.path.as_mut().context("no compute conversion")?;
        let converted = path.convert(picture)?;
        let slot = session.imported_slot(importer, converted.key, converted.shared.clone())?;
        Ok((slot, converted))
    }

    /// Drain queued CUDA work for `slot` after a failed submission.
    fn finish_failed_submit(&mut self, session: &mut Session, slot: usize) -> Result<()> {
        if let Some((_, importer)) = self.path.as_ref() {
            session.finish_imported_slot(importer, slot)?;
        }
        Ok(())
    }
}

impl Encoder {
    /// Has the pictures converted on the compute queue from now on, when the stream qualifies and
    /// the setting allows it. Failing only leaves a warning.
    pub(crate) fn convert_beside(&mut self, tuning: &Config, allowed: bool) {
        let stream = &self.session.stream;
        let choice = nvenc_444::Beside::new(tuning, stream, self.session.chroma_packing, allowed);
        if !choice.wanted() {
            return;
        }
        let (width, height) = (stream.width, stream.height);
        let max_targets = self.tuning.d3d12_max_in_flight() + 2;
        let started = Instant::now();
        let made = self
            .session
            .cuda
            .as_ref()
            .context("no CUDA session")
            .and_then(Importer::new)
            .and_then(|importer| {
                Ok((
                    Planes::new(&self.gpu, tuning, width, height, max_targets, true).or_else(
                        |error| {
                            if crate::device_loss::DeviceLost::from_error(&error).is_some() {
                                return Err(error);
                            }
                            self.warn_array(&error);
                            Planes::new(&self.gpu, tuning, width, height, max_targets, false)
                        },
                    )?,
                    importer,
                ))
            });
        self.conversion_setup += started.elapsed();
        match made {
            Ok((planes, importer)) => {
                tracing::info!(
                    width,
                    height,
                    "NVENC's 10-bit 4:4:4 pictures are converted on the D3D12 compute queue"
                );
                self.beside.start(choice, Box::new(planes), importer);
            }
            Err(error) => {
                self.beside.choice = choice;
                self.stop_beside(&error);
            }
        }
    }

    fn warn_array(&self, error: &anyhow::Error) {
        let message = format!(
            "NVENC is copying 10-bit 4:4:4 through a shared texture because the shared buffer was refused ({error:#})."
        );
        tracing::warn!("{message}");
        self.warnings.set("encoder_conversion", &message);
    }

    /// Ends it for this stream and tells the person why.
    fn stop_beside(&mut self, error: &anyhow::Error) {
        if let Some((path, _)) = self.beside.path.take() {
            if still_running(error) {
                // CUDA may still read the texture.
                std::mem::forget(path);
            } else {
                // It may wait for work that hangs, which must not hold up the next picture. Without
                // a thread it goes here, and that wait has its limit.
                let _ = crate::capture::ahead::on_the_side("nvenc-compute-end", move || drop(path));
            }
        }
        // A new encoder of this stream does not try it again.
        self.mark_compute_fallback();
        let reason = format!("{error:#}");
        if let Some(message) = self.beside.choice.stop(&reason) {
            tracing::warn!(
                error = %reason,
                "NVENC's 10-bit 4:4:4 compute conversion stopped; this stream goes on with D3D11 conversion"
            );
            self.warnings.set("encoder_conversion", &message);
        }
    }

    /// `image` on its way through the compute queue to NVENC. None is the usual way.
    pub(super) fn submit_beside(
        &mut self,
        image: &GpuImage,
        idr: bool,
    ) -> Result<Option<Submitted>> {
        if !self.beside.wanted() {
            return Ok(None);
        }
        match self.try_beside(image, idr) {
            Ok(submitted) => Ok(Some(submitted)),
            // The card is gone for either way, and a new encoder may try both again.
            Err(error)
                if crate::device_loss::DeviceLost::d3d11(&self.gpu.device).is_some()
                    || crate::device_loss::DeviceLost::from_error(&error).is_some() =>
            {
                Err(error)
            }
            Err(error) => {
                self.stop_beside(&error);
                // The session's stream may never move again.
                if still_running(&error) {
                    return Err(error);
                }
                Ok(None)
            }
        }
    }

    fn try_beside(&mut self, image: &GpuImage, idr: bool) -> Result<Submitted> {
        anyhow::ensure!(
            crate::compute::shareable(&image.texture),
            nvenc_444::NOT_SHARED
        );
        // Keep pending async CUDA frames below `d3d12_max_in_flight()` before
        // acquiring a new `Planes` target so bursts never exhaust `Converter`'s
        // bounded target pool (`d3d12_max_in_flight() + 2`, leaving room for
        // `last_converted` and the next target).
        self.session
            .ensure_pending_below(self.tuning.d3d12_max_in_flight(), COMPLETION_TIMEOUT)?;
        let config = self.session.conversion_config(&self.config).clone();
        let picture = Picture {
            image,
            config: &config,
            luminance: self.luminance,
            overlay: self.overlay.as_ref(),
        };
        let (slot, converted) = match self.beside.input(&mut self.session, &picture) {
            Err(error)
                if error.is::<LinearRefused>()
                    && !still_running(&error)
                    && crate::device_loss::DeviceLost::from_error(&error).is_none()
                    && crate::device_loss::DeviceLost::d3d11(&self.gpu.device).is_none() =>
            {
                self.warn_array(&error);
                // A later pool allocation can fail while earlier buffers are with NVENC.
                // Drain and unregister those slots before replacing their converter.
                self.session.clear_inputs()?;
                self.beside
                    .path
                    .as_mut()
                    .context("no compute conversion")?
                    .0
                    .use_array()?;
                self.beside.input(&mut self.session, &picture)?
            }
            result => result?,
        };
        let kept = Kept::Imported {
            _texture: converted.texture,
        };
        self.attach_focus(idr, None);
        if let Err(error) = self.session.submit_frame(
            slot,
            Some(kept.clone()),
            idr,
            image.captured,
            None,
            // `imported_slot` has ordered the GPU wait and any required copy.
            true,
        ) {
            self.beside.finish_failed_submit(&mut self.session, slot)?;
            return Err(error);
        }
        if let Some(encoder::HdrStatsBox::Gpu(stats)) = self.stats.as_mut() {
            // The statistics stay a D3D11 pass, which must find the capture finished.
            // The picture is with NVENC already, so it must not go there again for their sake.
            match image.order_d3d11() {
                Ok(()) => stats.queue_values(image, converted.values),
                Err(error) => tracing::debug!(%error, "no HDR statistics of this picture"),
            }
        }
        Ok(Submitted {
            slot,
            key: converted.key,
            kept,
        })
    }

    #[cfg(test)]
    pub(super) fn beside_for_test(&mut self, path: Box<dyn Convert>) -> Result<()> {
        let tuning = Config::parse(&format!("{} = true\n", nvenc_444::SETTING))?;
        let choice = nvenc_444::Beside::new(&tuning, &self.session.stream, 0, true);
        anyhow::ensure!(choice.wanted());
        let importer = Importer::new(self.session.cuda.as_ref().context("no CUDA session")?)?;
        self.beside.start(choice, path, importer);
        Ok(())
    }
}

struct CachedHandles {
    key: usize,
    texture: Arc<OwnedHandle>,
    bytes: u64,
    fence: Option<Arc<OwnedHandle>>,
}

/// The real conversion.
pub(super) struct Planes {
    /// By texture, which the converter keeps for its life. Dropped after the converter, whose
    /// textures they name.
    converter: Converter,
    handles: Vec<CachedHandles>,
    linear: bool,
    dimensions: (u32, u32, usize),
}

impl Planes {
    pub(super) fn new(
        gpu: &Device,
        tuning: &Config,
        width: u32,
        height: u32,
        max_targets: usize,
        linear: bool,
    ) -> Result<Self> {
        let compute = Compute::for_device_for_config(&gpu.device, tuning)
            .context("opening the compute queue")?;
        Self::prepare(compute, width, height, max_targets, linear)
    }

    fn prepare(
        compute: Arc<Compute>,
        width: u32,
        height: u32,
        max_targets: usize,
        linear: bool,
    ) -> Result<Self> {
        let mut converter = Converter::new_planes444(compute, width, height, linear)
            .context("preparing the compute conversion")?;
        converter.set_max_targets(max_targets);
        converter
            .prepare_yuv()
            .context("making the compute conversion's textures")?;
        Ok(Self {
            converter,
            handles: Vec::new(),
            linear,
            dimensions: (width, height, max_targets),
        })
    }

    fn shared(
        &mut self,
        texture: &ID3D12Resource,
        fence: &ID3D12Fence,
        value: u64,
    ) -> Result<Shared> {
        let key = texture.as_raw() as usize;
        if let Some(cached) = self.handles.iter().find(|known| known.key == key) {
            return Ok(Shared {
                linear: self.linear,
                resource: Some(texture.clone()),
                handle: HANDLE(cached.texture.as_raw_handle()),
                _owner: Some(cached.texture.clone()),
                bytes: cached.bytes,
                fence: Some(SharedFence {
                    handle: cached
                        .fence
                        .as_ref()
                        .map(|owner| HANDLE(owner.as_raw_handle())),
                    _owner: cached.fence.clone(),
                    d3d12: Some(fence.clone()),
                    value,
                }),
            });
        }
        let device = &self.converter.compute().device;
        // SAFETY: both objects are live, and the texture and fence were created shared on this
        // device. Each new NT handle is owned at once.
        let (tex_owner, bytes, fence_owner) = unsafe {
            anyhow::ensure!(
                device.GetNodeCount() == 1,
                "CUDA can only import a single-node graphics device's texture"
            );
            let bytes = device
                .GetResourceAllocationInfo(0, &[texture.GetDesc()])
                .SizeInBytes;
            anyhow::ensure!(
                bytes != 0 && bytes != u64::MAX,
                "invalid D3D12 allocation size for the converted picture"
            );
            let handle = device.CreateSharedHandle(texture, None, GENERIC_ALL.0, None)?;
            anyhow::ensure!(
                !handle.is_invalid(),
                "D3D12 returned an invalid shared handle for the converted picture"
            );
            let tex_owner = Arc::new(OwnedHandle::from_raw_handle(handle.0));
            let fence_owner = match device.CreateSharedHandle(fence, None, GENERIC_ALL.0, None) {
                Ok(handle) if !handle.is_invalid() => {
                    Some(Arc::new(OwnedHandle::from_raw_handle(handle.0)))
                }
                Ok(_) => None,
                Err(error) => {
                    tracing::debug!(
                        %error,
                        "D3D12 fence handle sharing unavailable; falling back to CPU fence wait"
                    );
                    None
                }
            };
            (tex_owner, bytes, fence_owner)
        };
        let shared = Shared {
            linear: self.linear,
            resource: Some(texture.clone()),
            handle: HANDLE(tex_owner.as_raw_handle()),
            _owner: Some(tex_owner.clone()),
            bytes,
            fence: Some(SharedFence {
                handle: fence_owner
                    .as_ref()
                    .map(|owner| HANDLE(owner.as_raw_handle())),
                _owner: fence_owner.clone(),
                d3d12: Some(fence.clone()),
                value,
            }),
        };
        self.handles.push(CachedHandles {
            key,
            texture: tex_owner,
            bytes,
            fence: fence_owner,
        });
        Ok(shared)
    }
}

impl Convert for Planes {
    fn use_array(&mut self) -> Result<()> {
        let (width, height, max_targets) = self.dimensions;
        *self = Self::prepare(
            self.converter.compute().clone(),
            width,
            height,
            max_targets,
            false,
        )?;
        Ok(())
    }

    fn convert(&mut self, picture: &Picture<'_>) -> Result<Converted> {
        let image = picture.image;
        let source = self
            .converter
            .compute()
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
        self.converter.release_completed();
        let shared = self
            .shared(&converted.texture, &converted.fence, converted.value)
            .context("sharing the converted picture")?;
        Ok(Converted {
            key: converted.texture.as_raw() as usize,
            texture: Some(converted.texture),
            shared,
            values: self.converter.values,
        })
    }
}
