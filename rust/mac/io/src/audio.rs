//! The sound of the whole Mac from ScreenCaptureKit, and Opus.
use crate::process::AudioProcess;
use anyhow::{Result, bail, ensure};
use butterpollo_media_policy::audio::{Resampler, mix_matrix};
use butterpollo_session::audio_scope::Identity;
use std::{
    sync::{Arc, Condvar, Mutex, PoisonError},
    time::{Duration, Instant},
};

mod capture;
mod opus;
pub use opus::{Opus, OpusDecoder};

/// The most the host lets wait; a reader later than this lost what came before.
const ROOM: Duration = Duration::from_millis(200);
/// macOS delivers this much at a time. Everything whole is read as it arrives, so only a late
/// reader finds several of them.
pub const DELIVERY_MS: u32 = 20;
/// macOS delivers silence as well: with nothing for this long, the capture is dead.
const DEAD: Duration = Duration::from_secs(3);
/// Front left and front right.
const STEREO_MASK: u32 = 3;

/// Samples between macOS's callback queue and the reader.
struct Inbox {
    waiting: Mutex<Waiting>,
    ready: Condvar,
}
struct Waiting {
    samples: Vec<f32>,
    lost: u64,
    failure: Option<String>,
    heard: Instant,
    trace: Option<Vec<butterpollo_media_policy::audio_cadence::Captured>>,
    position: u64,
}
impl Inbox {
    const LIMIT: usize =
        ROOM.as_millis() as usize * capture::RATE as usize / 1000 * capture::CHANNELS;

    fn new(trace: bool) -> Self {
        Self {
            waiting: Mutex::new(Waiting {
                samples: Vec::with_capacity(Self::LIMIT),
                lost: 0,
                failure: None,
                heard: Instant::now(),
                trace: trace.then(Vec::new),
                position: 0,
            }),
            ready: Condvar::new(),
        }
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, Waiting> {
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
    /// Stereo samples in turns.
    fn push(&self, samples: &[f32]) {
        let mut waiting = self.lock();
        let frames = (samples.len() / capture::CHANNELS) as u64;
        let position = waiting.position;
        waiting.position += frames;
        waiting.heard = Instant::now();
        if let Some(trace) = &mut waiting.trace {
            let now = crate::os_helpers::qpc_ms();
            trace.push(butterpollo_media_policy::audio_cadence::Captured {
                read_ms: now,
                device_qpc_ms: now,
                position,
                frames: frames as u32,
                flags: 0,
            });
        }
        if waiting.samples.len() + samples.len() > Self::LIMIT {
            waiting.lost += frames;
        } else {
            waiting.samples.extend_from_slice(samples);
        }
        drop(waiting);
        self.ready.notify_one();
    }
    /// macOS had these frames and they could not be read. They do not count as heard: a capture
    /// that gives nothing else is dead.
    fn lose(&self, frames: usize) {
        let mut waiting = self.lock();
        waiting.position += frames as u64;
        waiting.lost += frames as u64;
    }
    fn fail(&self, error: String) {
        self.lock().failure.get_or_insert(error);
        self.ready.notify_one();
    }
}

/// Everything the Mac plays, mixed to the channels the stream has.
pub struct Loopback {
    _capture: Option<capture::Capture>,
    application: Option<AudioProcess>,
    inbox: Arc<Inbox>,
    /// The other half of the exchange with the callback queue, so neither side allocates.
    taken: Vec<f32>,
    mixed: Vec<f32>,
    matrix: Vec<Vec<f32>>,
    resampler: Resampler,
    output_rate: u32,
    trimmed: u64,
    delivered: Option<u64>,
    drained: Option<Instant>,
}
impl Loopback {
    pub fn new(output_channels: usize) -> Result<Self> {
        Self::new_sink(output_channels, "")
    }
    pub fn new_sink(output_channels: usize, sink: &str) -> Result<Self> {
        Self::new_sink_traced(output_channels, sink, false)
    }
    /// [`Self::new_sink`], recording every captured packet for `drain_trace` when `trace` is set.
    pub fn new_sink_traced(output_channels: usize, sink: &str, trace: bool) -> Result<Self> {
        Self::new_sink_rate_traced(output_channels, capture::RATE, sink, trace)
    }
    /// `_sink` is not asked for: macOS captures what programs play, on whichever device.
    pub fn new_sink_rate_traced(
        output_channels: usize,
        output_rate: u32,
        _sink: &str,
        trace: bool,
    ) -> Result<Self> {
        let mut loopback = Self::detached(output_channels, output_rate, trace)?;
        loopback._capture = Some(capture::Capture::open(loopback.inbox.clone(), None)?);
        Ok(loopback)
    }
    fn detached(output_channels: usize, output_rate: u32, trace: bool) -> Result<Self> {
        let matrix = mix_matrix(capture::CHANNELS, STEREO_MASK, output_channels)?;
        let mut resampler =
            Resampler::with_output_rate(capture::RATE, output_rate, output_channels)?;
        resampler.preallocate_drift_table();
        Ok(Self {
            _capture: None,
            application: None,
            inbox: Arc::new(Inbox::new(trace)),
            taken: Vec::with_capacity(Inbox::LIMIT),
            mixed: Vec::new(),
            matrix,
            resampler,
            output_rate,
            trimmed: 0,
            delivered: None,
            drained: None,
        })
    }
    pub fn for_application(process: AudioProcess, channels: usize, rate: u32) -> Result<Self> {
        ensure!(process.alive(), "game exited before capture");
        let mut capture = Self::detached(channels, rate, false)?;
        capture._capture = Some(capture::Capture::open(
            capture.inbox.clone(),
            Some(process.identity.pid),
        )?);
        ensure!(process.alive(), "game changed during audio setup");
        capture.application = Some(process);
        Ok(capture)
    }
    pub fn process_identity(&self) -> Option<Identity> {
        self.application.as_ref().map(|p| p.identity)
    }
    pub fn current(&self) -> bool {
        self.application.as_ref().is_none_or(AudioProcess::alive)
    }
    pub fn continue_from(&mut self, _old: &mut Self) -> bool {
        false
    }
    /// Wait up to `timeout` for captured audio.
    pub fn wait(&self, timeout: Duration) {
        let _ = self
            .inbox
            .ready
            .wait_timeout_while(self.inbox.lock(), timeout, |waiting| {
                waiting.samples.is_empty() && waiting.failure.is_none()
            });
    }
    pub fn event_driven(&self) -> bool {
        true
    }
    pub fn source(&self) -> (usize, u32) {
        (capture::CHANNELS, STEREO_MASK)
    }
    /// How much audio is held between reads.
    pub fn buffer(&self) -> Duration {
        ROOM
    }
    /// The time since the previous call, None on the first.
    pub fn since_drained(&mut self) -> Option<Duration> {
        let now = Instant::now();
        self.drained
            .replace(now)
            .map(|at| now.saturating_duration_since(at))
    }
    /// None when no audio arrived since the last call, else how much was lost before it
    /// because there was no room.
    pub fn take_delivered(&mut self) -> Option<Duration> {
        self.delivered
            .take()
            .map(|frames| Duration::from_secs_f64(frames as f64 / f64::from(capture::RATE)))
    }
    /// How much captured audio this host discarded since the last call, in 48 kHz samples.
    pub fn take_trimmed(&mut self) -> u64 {
        std::mem::take(&mut self.trimmed)
    }
    pub fn queued_frames_48k(&self) -> u64 {
        self.resampler.queued() as u64
    }
    /// What this capture holds that will never be sent because it is being dropped.
    pub fn take_discarded(&mut self) -> u64 {
        self.take_trimmed() + self.queued_frames_48k()
    }
    /// Moves what waits into the resampler queue, so a capture being retired counts it.
    pub fn drain_pending(&mut self) {
        let lost = {
            let mut waiting = self.inbox.lock();
            if waiting.samples.is_empty() {
                return;
            }
            std::mem::swap(&mut waiting.samples, &mut self.taken);
            std::mem::take(&mut waiting.lost)
        };
        *self.delivered.get_or_insert(0) += lost;
        self.mixed.clear();
        for frame in self.taken.as_chunks::<{ capture::CHANNELS }>().0 {
            // A NaN from a program becomes silence.
            let frame = frame.map(|v| if v.is_finite() { v.clamp(-1., 1.) } else { 0. });
            self.mixed.extend(
                self.matrix
                    .iter()
                    .map(|row| (frame[0] * row[0] + frame[1] * row[1]).clamp(-1., 1.)),
            );
        }
        self.taken.clear();
        self.trimmed += self.resampler.push_slice_clamped(&self.mixed) as u64;
    }
    /// Moves the packets traced since the last call into `into`.
    pub fn drain_trace(&mut self, into: &mut butterpollo_media_policy::audio_cadence::Trace) {
        let mut waiting = self.inbox.lock();
        for entry in waiting.trace.iter_mut().flat_map(|trace| trace.drain(..)) {
            into.capture(entry);
        }
    }
    pub fn read(&mut self, frames: usize) -> Result<Option<Vec<f32>>> {
        let mut out = Vec::new();
        Ok(self.read_into(frames, &mut out)?.then_some(out))
    }
    /// As [`Self::read`], into `out` (emptied first): whether a whole packet was there.
    pub fn read_into(&mut self, frames: usize, out: &mut Vec<f32>) -> Result<bool> {
        ensure!(self.current(), "game audio process ended");
        self.drain_pending();
        {
            let waiting = self.inbox.lock();
            if let Some(error) = &waiting.failure {
                bail!("{error}");
            }
            ensure!(
                waiting.heard.elapsed() < DEAD,
                "macOS stopped sending sound"
            );
        }
        // Two packets stay once a late read left more than one delivery on top of the 30 ms the
        // other hosts allow.
        let rate = u64::from(self.output_rate);
        let packets_ms = |count: u64| (frames as u64 * count * 1000).div_ceil(rate) as u32;
        let dropped = self
            .resampler
            .bound(packets_ms(3).max(30) + DELIVERY_MS, packets_ms(2).max(1));
        if dropped > 0 {
            self.trimmed += dropped as u64;
            tracing::debug!("audio capture backlog dropped");
        }
        Ok(self.resampler.read_into(frames, out))
    }
}
#[derive(Default)]
pub struct ProcessFollower;
impl ProcessFollower {
    pub fn new() -> Self {
        Self
    }
    pub fn wait(&self, interval: Duration) {
        std::thread::sleep(interval)
    }
    pub fn clear(&mut self) {}
    pub fn follow(
        &mut self,
        _process: AudioProcess,
        _family: &[Identity],
        _channels: usize,
        _rate: u32,
        _cancelled: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<Option<Loopback>> {
        bail!("Application sound capture isn't available on macOS yet")
    }
}
pub struct ProcessActivation(std::convert::Infallible);
impl ProcessActivation {
    pub fn new(_process: AudioProcess) -> Result<Self> {
        bail!("Application sound capture isn't available on macOS yet")
    }
    pub fn poll(&self, _channels: usize) -> Result<Option<Loopback>> {
        bail!("Application sound capture isn't available on macOS yet")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(from: usize, frames: usize) -> Vec<f32> {
        (from..from + frames)
            .flat_map(|frame| {
                let value = (frame % 1000) as f32 / 1000.;
                [value, -value]
            })
            .collect()
    }

    #[test]
    fn every_sample_macos_delivers_goes_out_once_and_in_order() {
        for (packet, channels) in [(240, 2), (480, 2), (240, 6)] {
            let mut sound = Loopback::detached(channels, 48_000, false).unwrap();
            let (mut sent, mut out) = (0, Vec::new());
            for delivery in 0..50 {
                sound.inbox.push(&ramp(delivery * 960, 960));
                while sound.read_into(packet, &mut out).unwrap() {
                    let wanted = ramp(sent, packet);
                    for (got, wanted) in out.chunks(channels).zip(wanted.chunks(2)) {
                        assert_eq!(&got[..2], wanted);
                    }
                    sent += packet;
                }
            }
            assert_eq!(sent, 50 * 960);
            assert_eq!(sound.take_trimmed(), 0);
            assert_eq!(sound.take_delivered(), Some(Duration::ZERO));
            assert_eq!(sound.take_delivered(), None);
        }
    }

    #[test]
    fn two_deliveries_at_once_are_kept_and_a_long_stall_keeps_only_the_newest() {
        let mut sound = Loopback::detached(2, 48_000, false).unwrap();
        let mut out = Vec::new();
        sound.inbox.push(&ramp(0, 960));
        sound.inbox.push(&ramp(960, 960));
        assert!(sound.read_into(240, &mut out).unwrap());
        assert_eq!((sound.take_trimmed(), out[2]), (0, 0.001));
        while sound.read_into(240, &mut out).unwrap() {}

        for delivery in 0..4 {
            sound.inbox.push(&ramp(delivery * 960, 960));
        }
        assert!(sound.read_into(240, &mut out).unwrap());
        assert_eq!(sound.take_trimmed(), 4 * 960 - 480);
        assert_eq!(sound.queued_frames_48k(), 240);

        // Past the room nothing more is taken, and the reader hears how much it missed.
        for _ in 0..12 {
            sound.inbox.push(&ramp(0, 960));
        }
        sound.drain_pending();
        assert_eq!(sound.take_delivered(), Some(Duration::from_millis(40)));
    }

    #[test]
    fn a_capture_that_failed_or_fell_silent_is_reported() {
        let mut sound = Loopback::detached(2, 48_000, false).unwrap();
        let mut out = Vec::new();
        assert!(!sound.read_into(240, &mut out).unwrap());
        sound.inbox.push(&[f32::NAN, 9., 0.5, -9.]);
        assert!(sound.read_into(2, &mut out).unwrap());
        assert_eq!(out, [0., 1., 0.5, -1.]);
        sound.inbox.lock().heard -= DEAD;
        // Sound that comes but can't be read is no sign of life.
        sound.inbox.lose(960);
        assert_eq!(sound.inbox.lock().lost, 960);
        assert!(sound.read_into(240, &mut out).is_err());
        sound.inbox.push(&ramp(0, 960));
        assert!(sound.read_into(240, &mut out).unwrap());
        sound.inbox.fail("the display went away".into());
        sound.wait(Duration::from_secs(60));
        let error = sound.read_into(240, &mut out).unwrap_err();
        assert_eq!(error.to_string(), "the display went away");
    }
}
