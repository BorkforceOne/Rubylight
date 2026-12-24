//! Workstation reads one private X root or one named Composite pixmap. Once a check fails,
//! release that connection permanently, even if a later window reuses the same XID.
use super::{Device, GpuImage, compositor, source::Frame, x11};
use anyhow::{Context, Result, ensure};
use butterpollo_config::config::Config;
use rubylight_linux_desktop::x11::PrivateDisplay;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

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

pub struct ExactWindow<'a> {
    display: PrivateDisplay,
    capture: Option<Box<x11::Capture>>,
    gpu: Device,
    desktop: bool,
    verify: Box<dyn Fn() -> Result<()> + 'a>,
}

impl<'a> ExactWindow<'a> {
    /// XShm timestamps are taken locally after the server completes its copy.
    pub const MAX_CAPTURE_LEAD: Duration = Duration::ZERO;

    pub fn open(
        window: usize,
        process: u32,
        size: (u32, u32),
        hdr: bool,
        config: &Config,
        verify: impl Fn() -> Result<()> + 'a,
    ) -> Result<Self> {
        ensure!(window != 0 && process != 0);
        let display = PrivateDisplay::current()?;
        Self::start(
            display,
            Some((window as u64, process)),
            size,
            hdr,
            config,
            verify,
        )
    }

    pub fn open_child_monitor(
        device: &str,
        monitor: usize,
        size: (u32, u32),
        hdr: bool,
        config: &Config,
        verify: impl Fn() -> Result<()> + 'a,
    ) -> Result<Self> {
        let display = PrivateDisplay::current()?;
        ensure!(
            monitor == display.root() as usize
                && device == display.name()
                && size == display.size(),
            "private monitor changed"
        );
        Self::start(display, None, size, hdr, config, verify)
    }

    fn start(
        display: PrivateDisplay,
        target: Option<(u64, u32)>,
        size: (u32, u32),
        hdr: bool,
        config: &Config,
        verify: impl Fn() -> Result<()> + 'a,
    ) -> Result<Self> {
        ensure!(!hdr, "the private X server supports SDR only");
        ensure!(
            super::for_cpu(config),
            "the private desktop requires software encoding"
        );
        verify()?;
        let capture = x11::Capture::private(&display, target).context(SurfaceLoss::Target)?;
        ensure!(capture.size() == size, SurfaceLoss::Size);
        let mut feed = Self {
            display,
            capture: Some(Box::new(capture)),
            gpu: Device::none(),
            desktop: target.is_none(),
            verify: Box::new(verify),
        };
        feed.recheck()?;
        Ok(feed)
    }

    fn checked<T>(
        &mut self,
        work: impl FnOnce(&Self, &mut x11::Capture) -> Result<T>,
    ) -> Result<T> {
        let mut capture = self.capture.take().context(SurfaceLoss::Retired)?;
        let result = work(self, &mut capture)?;
        self.capture = Some(capture);
        Ok(result)
    }

    pub fn recheck(&mut self) -> Result<()> {
        self.checked(|feed, capture| {
            (feed.verify)()?;
            feed.display.check().context(SurfaceLoss::Target)?;
            capture.events().context(SurfaceLoss::Closed)
        })
    }

    pub fn refresh(&mut self) -> Result<()> {
        self.recheck()?;
        self.capture
            .as_mut()
            .context(SurfaceLoss::Retired)?
            .refresh();
        Ok(())
    }

    pub fn damage_fd(&self) -> Option<std::os::fd::BorrowedFd<'_>> {
        self.capture.as_ref()?.damage_fd()
    }

    pub fn arrived(&mut self) -> Option<bool> {
        // Loss needs a look too. The next check reports that the surface was retired.
        Some(
            self.checked(|feed, capture| {
                feed.display.check()?;
                Ok(capture.arrived()?)
            })
            .unwrap_or(true),
        )
    }

    /// The worker surrounds this call with binding checks and discards a failed result.
    pub fn next_gpu_between_checks(&mut self, origin: u64) -> Result<Option<Arc<GpuImage>>> {
        self.checked(|feed, capture| {
            let Some(frame) = capture.take_dirty().context(SurfaceLoss::Closed)? else {
                return Ok(None);
            };
            let mut image = compositor::picture(Frame::X11(frame), &feed.gpu, feed.desktop);
            ensure!(
                image.wgc_stamp.is_some(),
                "missing private capture timestamp"
            );
            image.origin = origin;
            image.published = Instant::now();
            Ok(Some(Arc::new(image)))
        })
    }

    pub fn next_gpu(&mut self, origin: u64) -> Result<Option<Arc<GpuImage>>> {
        self.recheck()?;
        let frame = self.next_gpu_between_checks(origin)?;
        self.recheck()?;
        Ok(frame)
    }
}
