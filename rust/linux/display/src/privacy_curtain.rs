//! Cover physical outputs that are outside every capture. Linux compositors
//! cannot exclude a window from an ordinary desktop capture.
use anyhow::{Context, Result, ensure};
use butterpollo_config::config::PrivacyCurtainMode;
use butterpollo_session::privacy_curtain::{Coverage, MonitorRect, select_target_monitors};
use rubylight_linux_desktop as desktop;
use std::{
    os::{
        fd::{AsFd, AsRawFd},
        unix::net::UnixStream,
    },
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::Duration,
};

mod wayland;
mod x11;

#[derive(Clone)]
pub struct PosterBitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}
pub struct CurtainSpec {
    pub mode: PrivacyCurtainMode,
    pub captured_output: Option<String>,
    pub poster: Option<PosterBitmap>,
}

/// Display identifiers can be connector names or stable device paths. If
/// even one is unresolved, covering the wrong display could hide the stream.
fn targets(captured: &str) -> Result<(u32, Vec<MonitorRect>)> {
    let monitors = crate::display::monitors()?;
    let total = monitors.iter().filter(|m| m.is_known_physical()).count() as u32;
    let mut names = Vec::new();
    for hint in captured.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if hint == desktop::gamescope::OUTPUT && desktop::gamescope::reserved() {
            names.push(hint);
        } else {
            let Some(monitor) = monitors.iter().find(|m| m.matches(hint)) else {
                return Ok((total, Vec::new()));
            };
            names.push(&monitor.display_name);
        }
    }
    let outputs = monitors
        .iter()
        .map(|m| {
            let (width, height) = m.head.logical();
            MonitorRect {
                device_id: m.device_id.clone(),
                display_name: m.display_name.clone(),
                x: m.head.position.0,
                y: m.head.position.1,
                width,
                height,
                is_virtual: !m.is_known_physical(),
            }
        })
        .collect::<Vec<_>>();
    let captured = names.join("\n");
    let mut selected = select_target_monitors(&outputs, Some(&captured), false);
    // Mirrored outputs may share an area of the same root window.
    selected.retain(|a| {
        !outputs.iter().any(|b| {
            b.matches_output(&captured)
                && a.x < b.x.saturating_add_unsigned(b.width)
                && b.x < a.x.saturating_add_unsigned(a.width)
                && a.y < b.y.saturating_add_unsigned(b.height)
                && b.y < a.y.saturating_add_unsigned(a.height)
        })
    });
    Ok((total, selected))
}

struct Stop {
    wake: UnixStream,
    emergency: AtomicBool,
}
impl Stop {
    fn dismiss(&self) {
        let _ = self.wake.shutdown(std::net::Shutdown::Write);
    }
}

/// Block until an event or a dismissal. No timer is needed for a static cover.
fn wait(display: &impl AsFd, wake: &UnixStream) -> Result<bool> {
    let descriptor = |fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let mut fds = [
        descriptor(display.as_fd().as_raw_fd()),
        descriptor(wake.as_raw_fd()),
    ];
    loop {
        // SAFETY: both descriptors and the poll array stay live until poll returns.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } >= 0 {
            return Ok(fds[1].revents == 0);
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error.into());
        }
    }
}

pub struct CurtainHandle {
    coverage: Coverage,
    stop: Option<Arc<Stop>>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for CurtainHandle {
    fn drop(&mut self) {
        if let Some(stop) = &self.stop {
            stop.dismiss();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

type Run = Box<dyn FnOnce(&mut Ready) -> Result<()> + Send>;
struct Ready(Option<mpsc::SyncSender<Result<()>>>);
impl Ready {
    fn mapped(&mut self) -> Result<()> {
        self.0
            .take()
            .context("privacy window already mapped")?
            .send(Ok(()))?;
        Ok(())
    }
}

impl CurtainHandle {
    pub fn coverage(&self) -> Coverage {
        let mut sample = self.coverage;
        if self.needs_retry() {
            sample.covered = 0;
        }
        sample
    }

    pub fn needs_retry(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub fn dismiss_signal(&self) -> Option<impl Fn() + Send + 'static> {
        let stop = self.stop.clone()?;
        Some(move || {
            stop.emergency.store(true, Ordering::Release);
            stop.dismiss();
        })
    }

    pub fn show(spec: CurtainSpec, on_emergency: impl Fn() + Send + 'static) -> Result<Self> {
        ensure!(
            spec.mode != PrivacyCurtainMode::Off,
            "privacy curtain is off"
        );
        let (total, targets) = targets(spec.captured_output.as_deref().unwrap_or_default())?;
        let mut handle = Self {
            coverage: Coverage {
                covered: targets.len() as u32,
                total,
            },
            stop: None,
            worker: None,
        };
        // Keep listening to output events even if only the captured display is
        // attached. A hotplug can then raise the first cover without a polling job.
        let poster = spec.poster.filter(|image| {
            !targets.is_empty()
                && spec.mode == PrivacyCurtainMode::Poster
                && image.width > 0
                && image.height > 0
                && image
                    .width
                    .checked_mul(image.height)
                    .and_then(|n| n.checked_mul(4))
                    .is_some_and(|n| n as usize == image.bgra.len())
        });
        let (ready, result) = mpsc::sync_channel(1);
        let (wake, cancel) = UnixStream::pair()?;
        let socket;
        let run: Run = if desktop::is_wayland() {
            let connection = desktop::connect()?;
            socket = connection.as_fd().try_clone_to_owned()?;
            Box::new(move |ready| wayland::run(connection, &targets, poster, ready, &cancel))
        } else {
            let (connection, screen) = desktop::x11::connect()?;
            socket = connection.stream().as_fd().try_clone_to_owned()?;
            Box::new(move |ready| x11::run(connection, screen, &targets, poster, ready, &cancel))
        };
        let stop = Arc::new(Stop {
            wake,
            emergency: AtomicBool::new(false),
        });
        handle.stop = Some(stop.clone());
        handle.worker = Some(
            std::thread::Builder::new()
                .name("privacy-curtain".into())
                .spawn(move || {
                    let mut ready = Ready(Some(ready));
                    let ended = run(&mut ready);
                    if let Some(waiting) = ready.0 {
                        let _ = waiting
                            .send(ended.and_then(|_| anyhow::bail!("privacy window closed")));
                    } else if stop.emergency.load(Ordering::Acquire) {
                        on_emergency();
                    }
                })?,
        );
        let raised = result.recv_timeout(Duration::from_secs(2));
        if raised.is_err() {
            // SAFETY: only to interrupt an unresponsive compositor during initial setup.
            unsafe { libc::shutdown(socket.as_raw_fd(), libc::SHUT_RDWR) };
        }
        raised.context("privacy window did not appear")??;
        Ok(handle)
    }
}

/// Scale a poster once per resize, retaining its aspect ratio. Stream rows
/// to the display's backing store without allocating another full image.
fn rows(
    image: &PosterBitmap,
    width: u32,
    height: u32,
    mut put: impl FnMut(u32, &[u8]) -> Result<()>,
) -> Result<()> {
    let factor = (width as f64 / image.width as f64).min(height as f64 / image.height as f64);
    let w = ((image.width as f64 * factor).round() as u32).clamp(1, width);
    let h = ((image.height as f64 * factor).round() as u32).clamp(1, height);
    let mut row = vec![0u8; width as usize * 4];
    let left = ((width - w) / 2) as usize * 4;
    for y in 0..h {
        let start = (y as usize * image.height as usize / h as usize) * image.width as usize;
        for (x, pixel) in row[left..]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .take(w as usize)
            .enumerate()
        {
            let from = (start + x * image.width as usize / w as usize) * 4;
            pixel.copy_from_slice(&image.bgra[from..from + 4]);
        }
        put((height - h) / 2 + y, &row)?;
    }
    Ok(())
}
