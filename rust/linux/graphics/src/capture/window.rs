//! Window capture is bound to the owning process and a native handle. The display selects
//! the encoder and supplies coordinates, never a substitute picture for a missing window.
use super::GpuImage;
use anyhow::{Context, Result, bail, ensure};
use butterpollo_config::config::Config;
use butterpollo_media_policy::app_window::Candidate;
pub use butterpollo_media_policy::app_window::WindowTarget;
use rubylight_linux_desktop::{
    self as desktop, RECT,
    windows::{self, Window},
};
use std::{sync::Arc, time::Duration};

const REFUSAL: &str = "Workstation child-desktop capture requires Windows";

fn lookup(id: u64, pid: u32) -> Result<Window> {
    ensure!(
        id != 0 && pid != 0,
        "a window needs its handle and owning process"
    );
    let window = if desktop::is_wayland() {
        crate::kwin::watch();
        let list = windows::capture_windows()?;
        let mut matches = list
            .iter()
            .filter(|w| w.id == id && w.pid == pid && w.source.is_some());
        let found = matches.next().cloned();
        ensure!(matches.next().is_none(), "ambiguous window identifier");
        found
    } else {
        windows::x11_window(id, pid)
    };
    let window = window.context("the app window closed or its owner changed")?;
    ensure!(
        !window.minimized
            && window.rect.right > window.rect.left
            && window.rect.bottom > window.rect.top,
        "the app window is minimised or empty"
    );
    Ok(window)
}

pub(super) fn resolve(target: &WindowTarget) -> Result<Window> {
    lookup(
        target.window,
        target
            .process
            .context("a capture target must name the window's process")?,
    )
}

pub fn check_window(target: &WindowTarget) -> Result<()> {
    resolve(target).map(drop)
}

/// A missing window can be on another workspace when a compositor reports only the current one.
pub fn app_windows_complete() -> bool {
    windows::all_workspaces()
}

pub fn app_windows() -> Result<Vec<Candidate>> {
    crate::kwin::watch();
    Ok(windows::capture_windows()?
        .iter()
        .map(|w| Candidate {
            id: w.id,
            pid: w.pid,
            // The stream's process-tree scan supplies executable names only when requested.
            exe: String::new(),
            title: w.title.clone(),
            width: w.rect.right.saturating_sub(w.rect.left),
            height: w.rect.bottom.saturating_sub(w.rect.top),
            visible: !w.minimized,
            minimized: w.minimized,
            owned: false,
            tool: false,
        })
        .collect())
}

pub fn foreground_window() -> Option<u64> {
    if !desktop::is_wayland() {
        return windows::x11_focused();
    }
    windows::focused().map(|w| w.id).filter(|id| *id != 0)
}

pub fn app_window_target(id: u64, pid: u32, client: bool) -> Result<String> {
    let rect = lookup(id, pid)?.rect;
    let shared = |output: &desktop::Output| {
        let r = output.rect;
        let width = i64::from(rect.right.min(r.right)) - i64::from(rect.left.max(r.left));
        let height = i64::from(rect.bottom.min(r.bottom)) - i64::from(rect.top.max(r.top));
        width.max(0).saturating_mul(height.max(0))
    };
    let outputs = desktop::outputs()?;
    let output = outputs
        .iter()
        .max_by_key(|output| shared(output))
        .filter(|output| shared(output) > 0)
        .context("the window is on no visible output")?;
    let target = WindowTarget::new(id, &output.name).owned_by(pid);
    Ok(if client { target.only_client() } else { target }.to_string())
}

pub fn window_target_rect(name: &str) -> Option<RECT> {
    let target = WindowTarget::parse(name).ok()??;
    Some(resolve(&target).ok()?.rect)
}

/// A closed or retired WGC surface cannot occur here.
pub type SurfaceLoss = std::convert::Infallible;

/// The capture of one of Workstation's windows, a feature of Windows hosts.
pub struct ExactWindow<'a> {
    never: std::convert::Infallible,
    _recheck: std::marker::PhantomData<&'a ()>,
}
impl<'a> ExactWindow<'a> {
    pub const MAX_CAPTURE_LEAD: Duration = Duration::from_millis(500);
    pub fn open(
        _window: usize,
        _process: u32,
        _size: (u32, u32),
        _hdr: bool,
        _config: &Config,
        _recheck: impl Fn() -> Result<()> + 'a,
    ) -> Result<Self> {
        bail!(REFUSAL)
    }
    pub fn open_child_monitor(
        _device: &str,
        _monitor: usize,
        _size: (u32, u32),
        _hdr: bool,
        _config: &Config,
        _recheck: impl Fn() -> Result<()> + 'a,
    ) -> Result<Self> {
        bail!(REFUSAL)
    }
    pub fn recheck(&self) -> Result<()> {
        match self.never {}
    }
    pub fn refresh(&mut self) -> Result<()> {
        match self.never {}
    }
    pub fn arrived(&self) -> Option<bool> {
        match self.never {}
    }
    pub fn next_gpu_between_checks(&mut self, _origin: u64) -> Result<Option<Arc<GpuImage>>> {
        match self.never {}
    }
    pub fn next_gpu(&mut self, _origin: u64) -> Result<Option<Arc<GpuImage>>> {
        match self.never {}
    }
}
