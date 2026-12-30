//! GPU stall probing isn't available on macOS yet.

use anyhow::{Result, bail};

pub struct Probe(std::convert::Infallible);

impl Probe {
    pub fn new(_luid: (u32, i32)) -> Result<Self> {
        bail!("GPU stall probing isn't available on macOS yet")
    }

    pub fn issue(&self) {
        match self.0 {}
    }

    pub fn done(&self) -> Result<bool> {
        match self.0 {}
    }
}
