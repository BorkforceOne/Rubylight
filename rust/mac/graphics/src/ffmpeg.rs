//! AC3 and E-AC3 encoding/decoding isn't available on macOS yet.

use anyhow::{Result, bail};
use std::path::Path;

pub const FRAME_SAMPLES: usize = 1536;

pub struct Ac3Encoder(std::convert::Infallible);

impl Ac3Encoder {
    pub fn new(_directory: &Path, _eac3: bool, _channels: u8, _bitrate: u32) -> Result<Self> {
        bail!("AC3/E-AC3 encoding isn't available on macOS yet")
    }

    pub fn encode(&mut self, _samples: &[f32]) -> Result<Vec<u8>> {
        match self.0 {}
    }

    pub fn encode_into(&mut self, _samples: &[f32], _out: &mut Vec<u8>) -> Result<()> {
        match self.0 {}
    }
}

pub struct Ac3Decoder(std::convert::Infallible);

impl Ac3Decoder {
    pub fn new(_directory: &Path, _eac3: bool) -> Result<Self> {
        bail!("AC3/E-AC3 decoding isn't available on macOS yet")
    }

    pub fn decode(&mut self, _frame: &[u8]) -> Result<(usize, Vec<f32>)> {
        match self.0 {}
    }
}

pub fn probe(_directory: &Path) -> Result<()> {
    bail!("AC3/E-AC3 encoding isn't available on macOS yet")
}
