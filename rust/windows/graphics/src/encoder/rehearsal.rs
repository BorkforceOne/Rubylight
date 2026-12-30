//! One throwaway encoder, made the way a stream makes its own. The codec probe encodes from a CPU
//! picture on the capture's D3D11 device; a stream converts on the D3D12 compute queue and, on
//! NVENC, encodes on that D3D12 device. Without a rehearsal the driver loads and compiles all of
//! that during the first stream after a host start, which took up to 5.7 s in recorded logs.

use super::Encoder;
use crate::{
    capture::{Device, GpuImage, GpuPool, Pixel, ahead},
    device_loss::DeviceLost,
};
use anyhow::{Context, Result};
use butterpollo_config::config::Config;
use butterpollo_media_policy::{encoder_focus, recorded_warnings, rtsp::Negotiated};
use std::time::{Duration, Instant};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;

/// How long the rehearsal waits for its one picture. An encoder that has not returned it by then
/// counts as hanging.
const PICTURE: Duration = Duration::from_secs(5);

/// What a rehearsal took, by the same parts as a stream's encoder.
#[derive(Clone, Copy, Debug)]
pub struct Rehearsed {
    pub backend: &'static str,
    pub total: Duration,
    /// The colour conversion's queue and shaders; `None` where the encoder does not tell.
    pub conversion: Option<Duration>,
    /// From the encoder to its first encoded picture; `None` when none came in time.
    pub picture: Option<Duration>,
}

impl Encoder {
    /// Makes an encoder for `stream` on the GPU a stream would use, encodes one grey picture and
    /// drops both. The process keeps its GPU scheduling class, so a game on this PC loses nothing,
    /// and no stream is given the queue made here ([`crate::compute::Compute`]). `stop` is asked
    /// between the driver calls, which cannot be interrupted; `None` when it stopped the rehearsal.
    /// A GPU that Windows reset meanwhile is always an error that carries [`DeviceLost`], whatever
    /// the encoder's own library reported.
    pub fn rehearse(
        stream: &Negotiated,
        config: &Config,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Rehearsed>> {
        let open = || super::types::probe_device(config.get("output_name", ""), config);
        Self::ahead_of_streams(open, |gpu| Self::rehearse_on(gpu, stream, config, stop))
    }

    /// The focus check ([`Self::probe_focus`]) on NVENC the way a stream runs it: with maps in a
    /// session on the conversion's D3D12 device, where the startup check's is on D3D11. Making
    /// that conversion takes too long for the startup check, so it comes after the rehearsal.
    /// `None` when `stop` ended it, or where the startup check says as much.
    pub fn check_stream_focus(
        stream: &Negotiated,
        config: &Config,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<encoder_focus::Support>> {
        let open = || super::types::probe_device(config.get("output_name", ""), config);
        Self::ahead_of_streams(open, |gpu| {
            let Some((mut encoder, ..)) = Self::like_a_stream(gpu, stream, config, stop)? else {
                return Ok(None);
            };
            if stop() || !matches!(&encoder, Self::Nvenc(e) if e.converts_on_compute()) {
                return Ok(None);
            }
            encoder.probe_focus().map(Some)
        })
    }

    /// Runs `act` on the device `open` makes. A launch that makes a display meanwhile waits until
    /// it is gone ([`ahead`]).
    fn ahead_of_streams<T>(
        open: impl FnOnce() -> Result<Device>,
        act: impl FnOnce(Device) -> Result<Option<T>>,
    ) -> Result<Option<T>> {
        // Before the device, so that it goes after it.
        let _early = ahead::early();
        let gpu = open()?;
        let device = gpu.device.clone();
        let result = act(gpu);
        match (DeviceLost::d3d11(&device), result) {
            (Some(lost), Ok(_)) => Err(lost.into()),
            (Some(lost), Err(error)) => Err(error.context(lost)),
            (None, result) => result,
        }
    }

    /// An encoder made as a stream makes its own, a grey picture for it, and how long it took.
    fn like_a_stream(
        gpu: Device,
        stream: &Negotiated,
        config: &Config,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<(Self, GpuImage, Duration)>> {
        if stop() {
            return Ok(None);
        }
        let (width, height) = (stream.width, stream.height);
        // Shareable like a capture's, or the encoder would convert on the graphics queue.
        let texture = GpuPool::shared()
            .acquire_texture(&gpu, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?
            .context("no picture for the encoder rehearsal")?;
        let image = GpuImage::from_texture(gpu, texture, width, height, Pixel::Bgra8, None);
        if stop() {
            return Ok(None);
        }
        let began = Instant::now();
        // These are the two long driver steps before opening AMF/NVENC.
        // Keep the queue alive for the constructor, but stop between them
        // and before the encoder if a launch arrived. Leave fallback and
        // device-loss reporting to the same constructor a stream uses.
        let queue = crate::compute::Compute::for_device_for_config(&image.gpu.device, config).ok();
        if let Some(queue) = &queue {
            let _ = queue.warm_yuv(stop);
        }
        if stop() {
            return Ok(None);
        }
        let encoder = Self::new_gpu_reported_with_compute(
            stream,
            &image,
            config,
            &recorded_warnings(),
            true,
        )?;
        Ok(Some((encoder, image, began.elapsed())))
    }

    fn rehearse_on(
        gpu: Device,
        stream: &Negotiated,
        config: &Config,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Rehearsed>> {
        let Some((mut encoder, image, total)) = Self::like_a_stream(gpu, stream, config, stop)?
        else {
            return Ok(None);
        };
        if stop() {
            return Ok(None);
        }
        let encoding = Instant::now();
        let mut done = !encoder
            .encode_gpu(&image, true, stream.bitrate_kbps)?
            .is_empty();
        while !done && encoding.elapsed() < PICTURE && !stop() {
            std::thread::sleep(Duration::from_millis(1));
            if stop() {
                return Ok(None);
            }
            done = !encoder.poll()?.is_empty();
        }
        if !done && stop() {
            return Ok(None);
        }
        Ok(Some(Rehearsed {
            backend: encoder.backend(),
            total,
            conversion: encoder.conversion_setup(),
            picture: done.then(|| encoding.elapsed()),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_display_waits_for_the_rehearsals_device() -> Result<()> {
        let gone = || !ahead::wait_gone(Duration::ZERO, &|| false).gave_up;
        let seen = std::cell::Cell::new(None);
        // A launch arrives while the device exists.
        let stop = || {
            seen.set(Some(gone()));
            true
        };
        let rehearsed = Encoder::ahead_of_streams(Device::warp_for_test, |gpu| {
            Encoder::rehearse_on(gpu, &Negotiated::default(), &Config::default(), &stop)
        })?;
        assert!(rehearsed.is_none());
        assert_eq!(seen.get(), Some(false));
        assert!(gone());
        Ok(())
    }
}
