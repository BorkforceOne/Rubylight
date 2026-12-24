//! Encoder focus on Linux. Only libx264 exposes a verified path here. Its macroblocks
//! match the policy's 16×16 still-age grid, so no resampling or frame delay is needed.
use super::{Encoder, Image, Negotiated, encoder_focus, native};
use crate::{capture::Pixel, compute::FocusSettings};
use anyhow::{Result, bail, ensure};
pub(super) use encoder_focus::Stats;
use encoder_focus::{
    Mode, Reason, Support,
    feedback::{self, Grid, PROBE_FRAMES, PROBE_WARMUP},
};
use std::time::Instant;

#[derive(Clone, Copy)]
pub(super) enum Request {
    Live(FocusSettings, Option<u32>),
    /// The startup probe makes each half important in turn.
    Probe(u32),
}

pub(super) struct Control {
    pub request: Option<Request>,
    refused: Option<(Reason, &'static str)>,
    size: (u32, u32),
    verify: Option<u32>,
}
impl Control {
    pub fn new(stream: &Negotiated, encoder: &native::Encoder, software: bool) -> Self {
        let refused = if stream.codec == 3 {
            Some((Reason::Pyrowave, Reason::Pyrowave.message()))
        } else if stream.chroma_packing != 0 {
            Some((Reason::Packed444, Reason::Packed444.message()))
        } else if !software || stream.codec != 0 || stream.ten_bit() {
            Some((
                Reason::CodecUnsupported,
                "Linux encoder focus requires software H.264 in 8-bit colour",
            ))
        } else if !encoder.supports_focus() {
            Some((
                Reason::CodecUnsupported,
                "x264 needs adaptive quantization enabled and single-pass progressive encoding for encoder focus",
            ))
        } else {
            None
        };
        Self {
            refused,
            size: stream.coded_size(),
            request: None,
            verify: None,
        }
    }
}

impl Encoder {
    pub fn set_focus(&mut self, settings: Option<FocusSettings>) -> Result<()> {
        if settings.is_some()
            && let Some((_, message)) = self.focus.refused
        {
            bail!("encoder focus: {message}");
        }
        self.focus.request = settings.map(|settings| Request::Live(settings, self.focus.verify));
        Ok(())
    }
    pub fn focus_needs_new_encoder(&self) -> bool {
        false
    }
    pub fn set_focus_verify(&mut self, every: Option<u32>) {
        self.focus.verify = every.map(|n| n.max(1));
        if let Some(Request::Live(_, value)) = &mut self.focus.request {
            *value = self.focus.verify;
        }
    }
    pub fn focus_stats(&self) -> Result<Stats, Reason> {
        if let Some((reason, _)) = self.focus.refused {
            return Err(reason);
        }
        Ok(self.worker.focus_stats())
    }
    pub fn take_focus_failure(&mut self) -> Option<anyhow::Error> {
        self.focus.request?;
        self.worker.take_focus_failure()
    }
    /// Run on the disposable startup encoder with its actual preset, VBV and slice delivery.
    pub fn probe_focus(&mut self) -> Result<Support> {
        if let Some((reason, message)) = self.focus.refused {
            return Ok(Support::Unsupported {
                reason,
                message: message.into(),
            });
        }
        ensure!(
            self.probe.is_some(),
            "cannot probe focus on a running stream"
        );
        let result = self.measure_focus();
        self.focus.request = None;
        result
    }
    fn measure_focus(&mut self) -> Result<Support> {
        let (width, height) = self.focus.size;
        let mut reader = native::QpReader::open()?;
        let mut grids = Vec::with_capacity(2 * PROBE_FRAMES as usize);
        let mut bytes = Vec::new();
        for frame in 0..PROBE_WARMUP + 2 * PROBE_FRAMES {
            self.focus.request = Some(Request::Probe(frame));
            let image = Image {
                width,
                height,
                stride: width as usize * 4,
                // At the 2 Mbps startup rate fresh grain at every pixel saturates x264's
                // VBV. Keep motion and residuals on both halves with 4×4 grain cells.
                bytes: feedback::probe_pixels::<4>(width, height, frame),
                captured: Instant::now(),
                pixel: Pixel::Bgra8,
            };
            bytes.clear();
            for picture in self.encode(&image, frame == 0, self.bitrate_kbps)? {
                ensure!(
                    frame == 0 || !picture.idr,
                    "unexpected IDR during the focus probe"
                );
                bytes.extend_from_slice(&picture.bytes);
            }
            if frame < PROBE_WARMUP {
                reader.read(&bytes, &mut [])?;
            } else {
                let mut qp = grid(self.focus.size);
                reader.read(&bytes, &mut qp.values)?;
                grids.push(qp);
            }
        }
        Ok(feedback::probe_verdict(0, grids).support)
    }
}

fn grid((width, height): (u32, u32)) -> Grid {
    let (width, height) = encoder_focus::grid(0, width, height);
    Grid {
        width,
        height,
        values: vec![0; (width * height) as usize],
    }
}

/// Owned by the encoder thread only while focus is requested.
pub(super) struct Map {
    size: (u32, u32),
    importance: Grid,
    ages: Vec<u8>,
    previous: Vec<u128>,
    noise_bits: Option<u32>,
    offsets: Vec<f32>,
    monitor: Option<Monitor>,
    pub stats: Stats,
}
impl Map {
    pub fn new(size: (u32, u32), stats: Stats) -> Self {
        Self {
            size,
            importance: grid(size),
            ages: Vec::new(),
            previous: Vec::new(),
            noise_bits: None,
            offsets: Vec::new(),
            monitor: None,
            stats,
        }
    }

    pub fn prepare(
        &mut self,
        request: Request,
        planes: &[native::Plane<'_>],
        keyframe: bool,
        recover: bool,
    ) {
        self.offsets.clear();
        match request {
            Request::Probe(frame) => {
                let blocks = (self.importance.width, self.importance.height);
                let Some(map) = feedback::probe_map(blocks, frame) else {
                    return;
                };
                self.importance = map;
            }
            Request::Live(settings, verify) => {
                self.analyse(planes, settings);
                // Changing focus live never requests a keyframe. The optional decoder can
                // start at the next natural IDR when verification was enabled mid-stream.
                match (&mut self.monitor, verify) {
                    (_, None) => self.monitor = None,
                    (Some(monitor), Some(every)) => monitor.every = every,
                    (None, Some(every)) if keyframe => match Monitor::new(self.size, every) {
                        Ok(monitor) => self.monitor = Some(monitor),
                        Err(error) => {
                            tracing::warn!(%error, "encoder focus QP feedback unavailable")
                        }
                    },
                    _ => {}
                }
            }
        }
        let values = &self.importance.values;
        let uniform = values.iter().all(|&value| value == values[0]);
        if encoder_focus::attach_for(keyframe, recover, false, uniform) {
            self.offsets.reserve(values.len());
            self.offsets.extend(
                encoder_focus::qp_offsets(values.iter().copied()).map(|delta| delta as f32),
            );
        } else if keyframe || recover {
            self.stats.skipped_recovery += 1;
        } else {
            self.stats.uniform += 1;
        }
    }

    /// Compare the final YUV, including the menu and embedded pointer. Each 16-byte row
    /// spans one macroblock on all three I444 planes and on both NV12 planes. A partial
    /// right or bottom block uses just the visible samples, never pitch padding.
    fn analyse(&mut self, planes: &[native::Plane<'_>], settings: FocusSettings) {
        let (width, height) = self.size;
        let cols = self.importance.width as usize;
        let noise = settings.levels.noise_bits.min(8);
        let fresh = self.noise_bits.replace(noise) != Some(noise);
        if fresh {
            let rows = planes
                .iter()
                .map(|p| p.data.len() / p.stride)
                .sum::<usize>();
            self.previous.resize(cols * rows, 0);
            self.ages.resize(self.importance.values.len(), 0);
        }
        for age in &mut self.ages {
            *age = age.saturating_add(1);
        }
        let mask = u128::from_ne_bytes([(255u16 << noise) as u8; 16]);
        let mut old = self.previous.chunks_exact_mut(cols);
        for (index, plane) in planes.iter().enumerate() {
            let block_height = if index > 0 && planes.len() == 2 {
                8
            } else {
                16
            };
            for (y, row) in plane.data.chunks_exact(plane.stride).enumerate() {
                let start = y / block_height * cols;
                let ages = &mut self.ages[start..start + cols];
                let prior = old.next().expect("one history row per input row");
                let (full, tail) = row[..width as usize].as_chunks::<16>();
                for ((bytes, previous), age) in full.iter().zip(prior.iter_mut()).zip(&mut *ages) {
                    let value = u128::from_ne_bytes(*bytes) & mask;
                    if std::mem::replace(previous, value) != value {
                        *age = 0;
                    }
                }
                if !tail.is_empty() {
                    let mut bytes = [0; 16];
                    bytes[..tail.len()].copy_from_slice(tail);
                    let value = u128::from_ne_bytes(bytes) & mask;
                    if std::mem::replace(&mut prior[full.len()], value) != value {
                        ages[full.len()] = 0;
                    }
                }
            }
        }
        if fresh {
            self.ages.fill(0);
        }
        for (i, value) in self.importance.values.iter_mut().enumerate() {
            let centre = if settings.mode == Mode::Centre {
                encoder_focus::centre_weight(
                    (i % cols) as u32,
                    (i / cols) as u32,
                    16,
                    width,
                    height,
                    settings.cursor,
                )
            } else {
                0
            };
            *value = encoder_focus::importance(
                u32::from(self.ages[i]),
                centre,
                settings.mode,
                &settings.levels,
            );
        }
    }

    pub fn encode(
        &mut self,
        encoder: &mut native::Encoder,
        number: i64,
        idr: bool,
        emit: &mut (dyn FnMut(native::Packet<'_>) + Send),
    ) -> Result<()> {
        let mut bytes = self.monitor.as_mut().map(|m| &mut m.bytes);
        let mut send = |packet: native::Packet<'_>| {
            if let Some(bytes) = &mut bytes {
                bytes.extend_from_slice(packet.data);
            }
            emit(packet);
        };
        if self.offsets.is_empty() {
            encoder.encode(number, idr, &mut send)?;
        } else {
            encoder.encode_focused(number, &mut self.offsets, &mut send)?;
            self.stats.maps += 1;
        }
        if let Some(monitor) = &mut self.monitor
            && let Err(error) =
                monitor.read(&self.importance, !self.offsets.is_empty(), &mut self.stats)
        {
            tracing::warn!(%error, "encoder focus QP feedback unreadable");
            self.monitor = None;
        }
        Ok(())
    }
}

/// Diagnostic only. Feed each picture to keep H.264 references intact, but sample
/// block QP only at the requested interval and only on a picture that carried a map.
struct Monitor {
    reader: native::QpReader,
    bytes: Vec<u8>,
    qp: Grid,
    every: u32,
    since: u32,
    sum: f64,
    samples: u64,
}
impl Monitor {
    fn new(size: (u32, u32), every: u32) -> Result<Self> {
        Ok(Self {
            reader: native::QpReader::open()?,
            bytes: Vec::new(),
            qp: grid(size),
            every,
            since: 0,
            sum: 0.,
            samples: 0,
        })
    }
    fn read(&mut self, importance: &Grid, attached: bool, stats: &mut Stats) -> Result<()> {
        self.since += u32::from(attached);
        if self.since >= self.every {
            self.reader.read(&self.bytes, &mut self.qp.values)?;
            if let Some(delta) = feedback::importance_delta(&self.qp, importance) {
                self.sum += f64::from(delta);
                self.samples += 1;
                stats.qp_delta = Some((self.sum / self.samples as f64) as f32);
            }
            self.since = 0;
        } else {
            self.reader.read(&self.bytes, &mut [])?;
        }
        self.bytes.clear();
        Ok(())
    }
}
