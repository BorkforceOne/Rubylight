//! Opus is usable without opening a sound device or requesting microphone access.
use crate::process::AudioProcess;
use anyhow::{Result, bail};
use butterpollo_session::audio_scope::Identity;
use std::time::Duration;
mod opus;
pub use opus::{Opus, OpusDecoder};
pub struct Loopback(std::convert::Infallible);
impl Loopback {
    pub fn new(_output_channels: usize) -> Result<Self> {
        bail!("Sound capture isn't available on macOS yet")
    }
    pub fn new_sink(_output_channels: usize, _sink: &str) -> Result<Self> {
        bail!("Sound capture isn't available on macOS yet")
    }
    pub fn new_sink_traced(_output_channels: usize, _sink: &str, _trace: bool) -> Result<Self> {
        bail!("Sound capture isn't available on macOS yet")
    }
    pub fn new_sink_rate_traced(
        _output_channels: usize,
        _output_rate: u32,
        _sink: &str,
        _trace: bool,
    ) -> Result<Self> {
        bail!("Sound capture isn't available on macOS yet")
    }
    pub fn process_identity(&self) -> Option<butterpollo_session::audio_scope::Identity> {
        match self.0 {}
    }
    pub fn current(&self) -> bool {
        match self.0 {}
    }
    pub fn continue_from(&mut self, _old: &mut Self) -> bool {
        match self.0 {}
    }
    pub fn wait(&self, _timeout: Duration) {
        match self.0 {}
    }
    pub fn event_driven(&self) -> bool {
        match self.0 {}
    }
    pub fn source(&self) -> (usize, u32) {
        match self.0 {}
    }
    pub fn buffer(&self) -> Duration {
        match self.0 {}
    }
    pub fn since_drained(&mut self) -> Option<Duration> {
        match self.0 {}
    }
    pub fn take_delivered(&mut self) -> Option<Duration> {
        match self.0 {}
    }
    pub fn take_trimmed(&mut self) -> u64 {
        match self.0 {}
    }
    pub fn queued_frames_48k(&self) -> u64 {
        match self.0 {}
    }
    pub fn take_discarded(&mut self) -> u64 {
        match self.0 {}
    }
    pub fn drain_pending(&mut self) {
        match self.0 {}
    }
    pub fn drain_trace(&mut self, _into: &mut butterpollo_media_policy::audio_cadence::Trace) {
        match self.0 {}
    }
    pub fn read(&mut self, _frames: usize) -> Result<Option<Vec<f32>>> {
        bail!("Sound capture isn't available on macOS yet")
    }
    pub fn read_into(&mut self, _frames: usize, _out: &mut Vec<f32>) -> Result<bool> {
        bail!("Sound capture isn't available on macOS yet")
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
