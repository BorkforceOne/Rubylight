//! A short cold-cache measurement of the hardware behind the browser's frame-rate offer.
use super::{Encoder, Plan, convert, plan::Codec};
use crate::capture::{Device, GpuImage, Image, Pixel};
use anyhow::{Result, ensure};
use butterpollo_config::config::Config;
use butterpollo_media_policy::rtsp::Negotiated;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

const MAX_RATE: u64 = 160 * 90 * 100;
const FRAMES: usize = 10;

impl Encoder {
    /// Keep a result only for the same chip, OS build and measurement revision.
    /// No screen access and no competition with a launch or a running stream.
    pub fn measured_throughput(&self, directory: &Path, stop: &dyn Fn() -> bool) -> Option<u64> {
        let codec = match self.plan.codec {
            Codec::H264 => 0,
            Codec::Hevc => 1,
            Codec::Av1 => return None,
        };
        Self::measure_codec(codec, directory, stop)
    }

    /// A retry uses only the codec number, long after the previous
    /// capability check's encoder has been released.
    pub fn measure_codec(codec: u8, directory: &Path, stop: &dyn Fn() -> bool) -> Option<u64> {
        if codec > 1 {
            return None;
        }
        let key = format!(
            "1 {} {}\n",
            crate::host_diag::chip()?,
            crate::host_diag::build_version()?
        );
        let path = directory.join(format!("videotoolbox-{codec}.txt"));
        if let Ok(text) = fs::read_to_string(&path)
            && let Some(rate) = text.strip_prefix(&key).and_then(|n| n.parse().ok())
            && (1..=MAX_RATE).contains(&rate)
        {
            return Some(rate);
        }
        let began = Instant::now();
        let cancel = || stop() || began.elapsed() >= Duration::from_millis(300);
        let rate = measure(codec, &cancel).ok()?;
        if cancel() {
            return None;
        }
        tracing::info!(
            codec,
            rate,
            ms = began.elapsed().as_millis(),
            "measured VideoToolbox throughput"
        );
        if let Err(error) = fs::write(path, format!("{key}{rate}")) {
            tracing::debug!(%error, "could not save the encoder measurement");
        }
        Some(rate)
    }
}

fn measure(codec: u8, stop: &dyn Fn() -> bool) -> Result<u64> {
    ensure!(!stop(), "measurement cancelled");
    let stream = Negotiated {
        codec,
        width: 2560,
        height: 1440,
        fps: 120,
        bitrate_kbps: 80_000,
        csc_mode: 2,
        ..Default::default()
    };
    let plan = Plan::new(&stream, &Config::default())?;
    let device = Device::none();
    let mut encoder = super::open(&stream, &device, &Config::default(), true)?;
    let mut converter = convert::Converter::new(plan)?;
    // Two different pre-uploaded surfaces. Do not count host memory copies or
    // media engine wakeup against the sustained rate.
    let mut inputs = Vec::new();
    for shift in [0, 11] {
        ensure!(!stop(), "measurement cancelled");
        let mut bytes = vec![0; 2560 * 1440 * 4];
        for (y, row) in bytes
            .as_chunks_mut::<{ 2560 * 4 }>()
            .0
            .iter_mut()
            .enumerate()
        {
            for (x, block) in row.chunks_mut(32 * 4).enumerate() {
                block.fill(((x * 73 + (y + shift) / 16 * 137) % 256) as u8);
            }
        }
        let now = Instant::now();
        let image = GpuImage::upload(
            &device,
            &Image {
                width: 2560,
                height: 1440,
                stride: 2560 * 4,
                bytes,
                captured: now,
                pixel: Pixel::Bgra8,
            },
        )?;
        inputs.push(GpuImage::from_pixel_buffer(
            device.clone(),
            converter.upload(&image)?,
            now,
            now,
        )?);
    }
    let timer = crate::timing::Timer::new()?;
    let (mut sent, mut received) = (0, 0);
    let mut began = None;
    while received < FRAMES {
        ensure!(!stop(), "measurement cancelled");
        if sent < FRAMES && encoder.backlog() < encoder.backlog_limit() {
            received += encoder.encode_gpu(&inputs[sent % 2], sent == 0, 0)?.len();
            sent += 1;
        } else {
            timer.until_or_signal(
                Instant::now() + Duration::from_millis(5),
                encoder.output_event().unwrap(),
            )?;
            received += encoder.poll()?.len();
        }
        if received >= 2 {
            began.get_or_insert_with(Instant::now);
        }
    }
    // Never extrapolate past 120 Hz. Keep one sixth in reserve for capture
    // and busy scenes, as in the release measurements on M5.
    let fps = ((FRAMES - 2) as f64 / began.unwrap().elapsed().as_secs_f64()).min(120.);
    Ok((fps * 160. * 90. * 5. / 6.) as u64)
}
