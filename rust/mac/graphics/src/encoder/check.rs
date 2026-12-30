//! Checks of the encoder before a stream needs it.

use super::{Encoder, Negotiated};
use crate::capture::{Device, Image, Pixel};
use anyhow::Result;
use butterpollo_config::config::Config;
use butterpollo_media_policy::encoder_focus;
use std::time::{Duration, Instant};

/// Pins the selected GPU across the codecs of one startup check.
#[derive(Default)]
pub struct SharedDevice(Option<Device>);

impl SharedDevice {
    pub fn next_gpu(
        &mut self,
        display: &str,
        tuning: &Config,
    ) -> Result<butterpollo_media_policy::encoder_start::Gpu> {
        Ok(crate::host_diag::capture_gpu(self.open(display, tuning)?))
    }

    pub(super) fn open(&mut self, display: &str, tuning: &Config) -> Result<&Device> {
        let device = match self.0.take() {
            Some(device) => device,
            None => Device::for_probe(
                display,
                tuning.get("adapter_name", ""),
                tuning.get("adapter_pnp_id", ""),
            )?,
        };
        Ok(self.0.insert(device))
    }
}

/// Time spent opening the selected encoder and waiting for its first picture.
#[derive(Clone, Copy, Debug)]
pub struct Rehearsed {
    pub backend: &'static str,
    pub total: Duration,
    pub conversion: Option<Duration>,
    pub picture: Option<Duration>,
}

impl Encoder {
    pub fn rehearse(
        stream: &Negotiated,
        config: &Config,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Rehearsed>> {
        if stop() {
            return Ok(None);
        }
        let began = Instant::now();
        let mut encoder = Self::new_options(stream, config.get("output_name", ""), config)?;
        if stop() {
            return Ok(None);
        }
        let image = Image {
            width: stream.width,
            height: stream.height,
            stride: stream.width as usize * 4,
            bytes: vec![128; stream.width as usize * stream.height as usize * 4],
            captured: Instant::now(),
            pixel: Pixel::Bgra8,
        };
        let submitted = Instant::now();
        let pictures = encoder.encode(&image, true, stream.bitrate_kbps)?;
        Ok(Some(Rehearsed {
            backend: encoder.backend(),
            total: began.elapsed(),
            conversion: encoder.conversion_setup(),
            picture: (!pictures.is_empty()).then(|| submitted.elapsed()),
        }))
    }

    pub fn check_stream_focus(
        stream: &Negotiated,
        config: &Config,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<encoder_focus::Support>> {
        if stop() {
            return Ok(None);
        }
        let mut encoder = Self::new_options(stream, config.get("output_name", ""), config)?;
        encoder.probe_focus().map(Some)
    }
}
