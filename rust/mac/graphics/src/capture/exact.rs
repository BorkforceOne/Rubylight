//! Exact window / Work desktop capture isn't available on macOS yet.

use super::GpuImage;
use anyhow::{Result, bail};
use butterpollo_config::config::Config;
use std::{marker::PhantomData, sync::Arc, time::Duration};

/// Numeric status codes shared with the host's window capture diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceLoss {
    Retired = 1,
    Target,
    Size,
    Closed,
}

impl std::fmt::Display for SurfaceLoss {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "captured surface lost: {self:?}")
    }
}

pub struct ExactWindow<'a>(std::convert::Infallible, PhantomData<&'a ()>);

impl<'a> ExactWindow<'a> {
    pub const MAX_CAPTURE_LEAD: Duration = Duration::ZERO;

    pub fn open(
        _window: usize,
        _process: u32,
        _size: (u32, u32),
        _hdr: bool,
        _config: &Config,
        _verify: impl Fn() -> Result<()> + 'a,
    ) -> Result<Self> {
        bail!("Window capture isn't available on macOS yet")
    }

    pub fn open_child_monitor(
        _device: &str,
        _monitor: usize,
        _size: (u32, u32),
        _hdr: bool,
        _config: &Config,
        _verify: impl Fn() -> Result<()> + 'a,
    ) -> Result<Self> {
        bail!("Work desktop capture isn't available on macOS yet")
    }

    pub fn recheck(&mut self) -> Result<()> {
        match self.0 {}
    }

    pub fn refresh(&mut self) -> Result<()> {
        match self.0 {}
    }

    pub fn damage_fd(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
        match self.0 {}
    }

    pub fn arrived(&mut self) -> Option<bool> {
        match self.0 {}
    }

    pub fn next_gpu_between_checks(&mut self, _origin: u64) -> Result<Option<Arc<GpuImage>>> {
        match self.0 {}
    }

    pub fn next_gpu(&mut self, _origin: u64) -> Result<Option<Arc<GpuImage>>> {
        match self.0 {}
    }
}
