//! Probing encoders uses the same render node that a stream would use.
use super::{Device, Encoder, Image, Negotiated, encoder_focus};
use crate::capture::{Pixel, ahead};
use anyhow::{Context, Result};
use butterpollo_config::config::Config;
use std::time::{Duration, Instant};

/// Pin the selected render node across the codecs of one startup check.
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
        if self
            .0
            .as_ref()
            .is_none_or(|gpu| crate::device_loss::DeviceLost::capture(gpu).is_some())
        {
            self.0 = Some(Device::for_probe(display, tuning.get("adapter_name", ""), tuning.get("adapter_pnp_id", ""))
                .context("the encoder could not open the configured GPU. Check the Graphics card setting and access to the render node")?);
        }
        self.0.as_ref().context("missing probe device")
    }
}

/// What a stream reports when VA-API does not start on an AMD GPU.
pub(super) fn amf_failed(error: anyhow::Error, adapter: &str) -> anyhow::Error {
    let os = crate::host_diag::cached().os.as_deref().unwrap_or_default();
    let driver = if os.starts_with("Fedora") {
        "Mesa with codec support (mesa-va-drivers-freeworld from RPM Fusion)"
    } else if os.starts_with("openSUSE") {
        "Mesa-libva with codec support"
    } else if os.starts_with("Ubuntu") || os.starts_with("Debian") {
        "mesa-va-drivers"
    } else {
        "Mesa with VA-API support"
    };
    error.context(format!(
        "the VA-API encoder could not start on {adapter}. Check that {driver} is installed and that this user may open the GPU's render node, or select another codec on the device"
    ))
}
/// What a stream reports when NVENC does not start on `adapter`.
pub(super) fn nvenc_failed(error: anyhow::Error, adapter: &str) -> anyhow::Error {
    error.context(format!(
        "NVENC could not start on {adapter}. Check that the NVIDIA driver and nvidia-utils are installed and match, close apps that record or stream with it, or select another codec on the device"
    ))
}
/// What a stream reports when VA-API does not start on an Intel GPU.
pub(super) fn qsv_failed(error: anyhow::Error, adapter: &str) -> anyhow::Error {
    error.context(format!(
        "the VA-API encoder could not start on {adapter}. Check that intel-media-driver is installed and that this user may open the GPU's render node, or select another codec on the device"
    ))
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
        let _early = ahead::early();
        let began = Instant::now();
        let mut encoder = Self::new_options(stream, config.get("output_name", ""), config)?;
        if stop() {
            return Ok(None);
        }
        // Vulkan's import context is the expensive part of NVENC's first launch.
        if encoder.backend == "nvenc" {
            let device = encoder.probe.as_ref().context("missing probe device")?;
            encoder._vulkan = Some(rubylight_linux_encode::prepare_nvenc(Some(
                device.render_node()?,
            ))?);
        }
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

/// Keep ANNOUNCE's packed refusal before PLAY, without running a codec.
pub fn packed_amd(tuning: &Config, stream: &Negotiated) -> Result<()> {
    packed_size(stream, |size| {
        let node = crate::capture::stream_node(tuning)?;
        let _launch = super::amd::enter("amf", node.to_str(), false)?;
        let display =
            rubylight_linux_encode::Vaapi::open(node.to_str().context("missing AMD node")?)?;
        Ok(display.packed(stream.codec == 2, stream.ten_bit(), size))
    })
}

fn packed_size(stream: &Negotiated, ask: impl FnOnce((u32, u32)) -> Result<bool>) -> Result<()> {
    anyhow::ensure!(
        stream.chroma_packing != 0 && matches!(stream.codec, 1 | 2),
        "invalid packed probe request"
    );
    stream.validate()?;
    anyhow::ensure!(
        ask(stream.coded_size())?,
        super::interrupted::messages::UNSUPPORTED
    );
    Ok(())
}

#[test]
fn amd_packed_announce_checks_the_whole_coded_surface_before_play() {
    let stream = Negotiated {
        width: 1920,
        height: 1080,
        fps: 60,
        codec: 1,
        bitrate_kbps: 20_000,
        chroma_packing: rubylight_protocol::packed444::VERSION,
        ..Default::default()
    };
    let small = packed_size(&stream, |(_, h)| Ok(h <= 1080)).unwrap_err();
    assert_eq!(small.to_string(), super::interrupted::messages::UNSUPPORTED);
    packed_size(&stream, |size| {
        assert_eq!(size, stream.coded_size());
        Ok(true)
    })
    .unwrap();
}
