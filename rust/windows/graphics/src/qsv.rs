//! Native Intel Quick Sync encoder for H.264, HEVC and AV1.
//!
//! Uses Intel oneVPL's C ABI, loaded directly from trusted Windows driver
//! locations (`libmfx64-gen.dll` or Media SDK 1.35 `libmfxhw64.dll`).
//! The session binds to the capture D3D11 device. Captured GPU textures are
//! converted with [`crate::gpu_color::Converter`] to NV12/P010, copied through
//! a single D3D11 staging texture into bounded system-memory oneVPL surfaces,
//! and submitted synchronously with bounded waits. Only hardware encoding is
//! accepted: software or partial acceleration is refused.

mod adapter;
mod config;
mod runtime;
mod session;
mod surface;

use crate::capture::{Device, GpuImage, Image, Pixel};
use crate::encoder::{Encoded, Unit};
use anyhow::{Context, Result, bail, ensure};
use butterpollo_config::config::Config;
use butterpollo_media_policy::{
    hdr::Metadata,
    rtsp::{MAX_BITRATE_KBPS, Negotiated},
};
use session::{RawFrame, Session};
use std::time::Instant;
use surface::{Shape, SurfaceSlot};
use windows::{
    Win32::Graphics::{
        Direct3D11::ID3D11Multithread,
        Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_FORMAT_P010},
    },
    core::Interface,
};

/// Bound on the application's reusable input surfaces. Synchronous encoding
/// normally uses one slot. Drivers can lock extra reference surfaces.
const MAX_SURFACES: usize = 8;
/// Headroom for static HDR10 SEI/OBU insertion on a keyframe.
const STATIC_HDR_HEADROOM: usize = 64;

pub struct Encoder {
    // Declared before the device so Drop closes the oneVPL session while the
    // D3D11 device and input surfaces still exist.
    session: Session,
    surfaces: Vec<SurfaceSlot>,
    staging: Option<surface::StagingTexture>,
    converter: Option<crate::gpu_color::Converter>,
    lock: ID3D11Multithread,
    gpu: Device,
    config: Negotiated,
    coded: Negotiated,
    shape: Shape,
    source: Option<(u32, u32, Pixel)>,
    luminance: [f32; 2],
    hdr_metadata: Metadata,
    /// The couch menu's panel, drawn into GPU frames by the conversion.
    pub(crate) overlay: Option<crate::overlay::Overlay>,
}

impl Encoder {
    pub fn new_device_options(
        config: &Negotiated,
        device: Device,
        tuning: &Config,
    ) -> Result<Self> {
        let adapter = device.display.adapter.clone();
        if !butterpollo_media_policy::encoder_gpu::is_intel(device.vendor) {
            bail!("{adapter} is not an Intel graphics adapter; Intel Quick Sync requires one");
        }
        let mut config = config.clone();
        config.sdr_tone_map |= tuning.hdr_sdr_tone_map();
        let coded = config::coded_config(&config)?;
        let shape = Shape::new(&coded)?;
        let bitrate = config.bitrate_kbps.clamp(1, MAX_BITRATE_KBPS);
        let session = Session::open(&coded, bitrate, &device)?;
        let lock: ID3D11Multithread = device
            .context
            .cast()
            .context("locking the Quick Sync D3D11 device context")?;
        let hdr_metadata = device.hdr_metadata();
        Ok(Self {
            session,
            surfaces: Vec::new(),
            staging: None,
            converter: None,
            lock,
            gpu: device,
            config,
            coded,
            shape,
            source: None,
            luminance: [100., 1.],
            hdr_metadata,
            overlay: None,
        })
    }

    pub fn log_stall(&self) {
        self.session.log_stall();
    }

    pub fn set_hdr_metadata(&mut self, metadata: Metadata) {
        self.hdr_metadata = metadata;
    }

    pub fn set_luminance(&mut self, luminance: [f32; 2]) {
        self.luminance = luminance;
        if let Some(converter) = self.converter.as_mut() {
            converter.set_luminance(luminance);
        }
    }

    /// Whether `image` lives on the same D3D11 device as this encoder.
    pub fn matches_capture_device(&self, image: &GpuImage) -> bool {
        self.gpu.device.as_raw() == image.gpu.device.as_raw()
    }

    /// When the encoder consumed the input of the last encode call.
    pub fn last_submitted(&self) -> Option<Instant> {
        self.session.last_submitted()
    }

    pub fn device_removed(&self) -> Option<crate::device_loss::DeviceLost> {
        self.session
            .lost()
            .or_else(|| crate::device_loss::DeviceLost::d3d11(&self.gpu.device))
    }

    /// The GPU this encoder opened on.
    pub fn adapter(&self) -> &str {
        &self.gpu.display.adapter
    }

    fn acquire_surface(&mut self) -> Result<usize> {
        if let Some(index) = self.surfaces.iter().position(|slot| slot.unlocked()) {
            return Ok(index);
        }
        ensure!(
            self.surfaces.len() < MAX_SURFACES,
            "Intel Quick Sync input surfaces are all locked; the driver is not returning frames"
        );
        let slot = SurfaceSlot::new(
            self.session.frame_info(),
            self.shape,
            self.session.uses_vpl(),
        )?;
        self.surfaces.push(slot);
        Ok(self.surfaces.len() - 1)
    }

    fn apply_bitrate(&mut self, bitrate: u32) -> Result<()> {
        let requested = bitrate.clamp(1, MAX_BITRATE_KBPS);
        let applied = self.session.applied_bitrate();
        if self.session.at_bitrate(requested) {
            return Ok(());
        }
        let since = self.session.bitrate_changed_at().elapsed();
        let due = if self.session.frame_index() == 0 {
            true
        } else if requested > applied {
            butterpollo_media_policy::encoder_backlog::bitrate_increase_due(
                applied, requested, since,
            )
        } else {
            butterpollo_media_policy::encoder_backlog::bitrate_decrease_due(
                applied, requested, since, true,
            )
        };
        if !due {
            return Ok(());
        }
        self.session
            .change_bitrate(requested)
            .with_context(|| format!("changing Quick Sync bitrate to {requested} Kbps"))
    }

    fn convert_frame(&mut self, image: &GpuImage) -> Result<usize> {
        let source = (image.width, image.height, image.pixel);
        if self.converter.is_none() || self.source != Some(source) {
            let converter = crate::gpu_color::Converter::new(&self.gpu, &self.config, source)?;
            self.converter = Some(converter);
            self.source = Some(source);
        }
        image.order_d3d11()?;
        let converter = self.converter.as_mut().context("Quick Sync converter")?;
        converter.set_luminance(self.luminance);
        converter.set_overlay(self.overlay.as_ref());
        let converted = converter.convert(image)?;
        let slot_index = self.acquire_surface()?;
        let format = if self.coded.ten_bit() {
            DXGI_FORMAT_P010
        } else {
            DXGI_FORMAT_NV12
        };
        let slot = self
            .surfaces
            .get_mut(slot_index)
            .context("Quick Sync input surface slot")?;
        surface::readback(
            &self.gpu,
            &self.lock,
            &mut self.staging,
            &converted,
            slot,
            self.shape,
            format,
        )?;
        Ok(slot_index)
    }

    pub fn encode_gpu(
        &mut self,
        image: &GpuImage,
        idr: bool,
        bitrate: u32,
    ) -> Result<Vec<Encoded>> {
        if let Some(lost) = self.device_removed() {
            return Err(anyhow::Error::new(lost).context("Intel Quick Sync device lost"));
        }
        if self.gpu.device.as_raw() != image.gpu.device.as_raw() {
            bail!("Intel Quick Sync capture device changed; recreate the encoder");
        }
        ensure!(
            image.width > 0 && image.height > 0,
            "Intel Quick Sync received an empty capture image"
        );
        let started = Instant::now();
        self.session.ready()?;
        self.apply_bitrate(bitrate)?;
        let slot_index = self.convert_frame(image)?;
        let headroom = static_hdr_headroom(&self.config);
        let raw = self.session.submit(
            &mut self.surfaces[slot_index],
            idr,
            image.captured,
            started,
            headroom,
        )?;
        let mut encoded = encoded_from(raw);
        if encoded.idr {
            ensure_static_hdr_frame(&self.config, &self.hdr_metadata, &mut encoded);
        }
        Ok(vec![encoded])
    }

    /// A CPU image, such as the codec probe's, goes through the same GPU
    /// conversion and readback as a captured frame.
    pub fn encode(&mut self, image: &Image, idr: bool, bitrate: u32) -> Result<Vec<Encoded>> {
        ensure!(
            self.overlay.is_none(),
            "couch menu: needs wgc_direct_encoder_input"
        );
        let gpu = GpuImage::upload(&self.gpu, image)?;
        self.encode_gpu(&gpu, idr, bitrate)
    }
}

fn encoded_from(raw: RawFrame) -> Encoded {
    Encoded {
        bytes: raw.bytes,
        framing: None,
        unit: Unit::Whole,
        idr: raw.idr,
        after_invalidation: false,
        ltr_marked: false,
        frame_cap_bytes: None,
        reencoded: false,
        frame_cap_target: None,
        latency: Some(raw.ready_at.saturating_duration_since(raw.started)),
        ready_at: Some(raw.ready_at),
        presentation: Some(raw.presentation),
    }
}

fn static_hdr_headroom(stream: &Negotiated) -> usize {
    if stream.hdr
        && !stream.sdr_10bit
        && !stream.hlg()
        && stream.codec != 0
        && stream.chroma_packing == 0
    {
        STATIC_HDR_HEADROOM
    } else {
        0
    }
}

/// Ensures HDR10 PQ keyframes carry static mastering-display and content-light
/// metadata even if the driver omits it, matching the NVENC fallback.
fn ensure_static_hdr_frame(stream: &Negotiated, metadata: &Metadata, frame: &mut Encoded) {
    if !frame.idr || !stream.hdr || stream.sdr_10bit || stream.hlg() || stream.chroma_packing != 0 {
        return;
    }
    let Some(codec) = butterpollo_media_policy::hdr_dynamic::Codec::from_video_format(stream.codec)
    else {
        return;
    };
    let _ = butterpollo_media_policy::hdr_static_sei::ensure_static_hdr_metadata(
        codec,
        &mut frame.bytes,
        metadata,
    );
}
