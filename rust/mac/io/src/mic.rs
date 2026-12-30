//! Microphone packets and playout are shared in butterpollo_session. No output device is opened.
use anyhow::{Result, bail};
use butterpollo_session::mic::{Conceal, Playout};
use std::{sync::Mutex, time::Duration};
pub struct Render(std::convert::Infallible);
impl Render {
    pub fn open(_id: &str) -> Result<Self> {
        bail!("Microphone playback isn't available on macOS yet")
    }
    pub fn period(&self) -> usize {
        match self.0 {}
    }
    pub fn wait(&self, _timeout: Duration) {
        match self.0 {}
    }
    pub fn fill(&mut self, _playout: &mut Playout) -> Result<usize> {
        bail!("Microphone playback isn't available on macOS yet")
    }
    pub fn fill_concealing(
        &mut self,
        _playout: &Mutex<Playout>,
        _conceal: &mut Conceal,
    ) -> Result<usize> {
        bail!("Microphone playback isn't available on macOS yet")
    }
}
