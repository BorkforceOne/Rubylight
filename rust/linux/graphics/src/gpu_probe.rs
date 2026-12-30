//! The stall watch checks the selected card on a device of its own.
use anyhow::{Context, Result};

pub struct Probe(rubylight_linux_encode::Probe);
impl Probe {
    pub fn new(luid: (u32, i32)) -> Result<Self> {
        let node = crate::capture::gpus()?
            .into_iter()
            .find(|gpu| gpu.luid == luid)
            .and_then(|gpu| gpu.node)
            .context("the stream's GPU no longer has a render node")?;
        crate::device_loss::DeviceLost::check(node.to_str())?;
        Ok(Self(rubylight_linux_encode::Probe::open(&node)?))
    }
    pub fn issue(&self) {
        self.0.issue();
    }
    pub fn done(&self) -> Result<bool> {
        Ok(self.0.done()?)
    }
}
