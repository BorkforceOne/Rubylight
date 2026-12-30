//! Cover physical outputs that are outside every capture. Linux compositors
//! cannot exclude a window from an ordinary desktop capture.
use anyhow::{Context, Result, ensure};
use butterpollo_config::config::PrivacyCurtainMode;
use butterpollo_session::privacy_curtain::{Coverage, MonitorRect, select_target_monitors};
use rubylight_linux_desktop as desktop;
use std::{
    os::{
        fd::{AsFd, AsRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    sync::{
        Arc, Mutex,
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
struct Poster {
    image: Option<PosterBitmap>,
    hint: String,
}

fn poster(mode: PrivacyCurtainMode, image: Option<PosterBitmap>, hint: String) -> Option<Poster> {
    let poster = image.filter(|image| {
        mode == PrivacyCurtainMode::Poster
            && image.width > 0
            && image.height > 0
            && image
                .width
                .checked_mul(image.height)
                .and_then(|n| n.checked_mul(4))
                .is_some_and(|n| n as usize == image.bgra.len())
    });
    (mode == PrivacyCurtainMode::Poster).then_some(Poster {
        image: poster,
        hint,
    })
}

pub struct CurtainSpec {
    pub mode: PrivacyCurtainMode,
    pub captured_output: Option<String>,
    pub poster: Option<PosterBitmap>,
}

/// Display identifiers can be connector names or stable device paths. If
/// even one is unresolved, covering the wrong display could hide the stream.
fn targets(captured: &str, live: &[&str]) -> Result<(u32, Vec<MonitorRect>)> {
    let monitors = crate::display::monitors()?;
    // The desktop watcher can lag behind this connection's registry/RandR
    // snapshot. An extra output might be physical even if it is not a target.
    ensure!(
        same_outputs(monitors.iter().map(|m| m.display_name.as_str()), live),
        "display list changed while starting the privacy curtain"
    );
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

fn same_outputs<'a>(known: impl Iterator<Item = &'a str>, live: &[&str]) -> bool {
    let mut known = known.collect::<Vec<_>>();
    known.sort_unstable();
    let mut actual = live.to_vec();
    actual.sort_unstable();
    !actual.contains(&"") && known == actual
}

#[test]
fn privacy_curtain_rejects_hotplug_before_subscription_even_if_the_watcher_lags() {
    let stale = ["virtual", "A"];
    let mut server = stale.to_vec();
    server.push("B"); // No event will follow on the new subscription.
    assert!(!same_outputs(stale.into_iter(), &server));
    assert!(same_outputs(["A", "B", "virtual"].into_iter(), &server));
    assert!(!same_outputs(["A", "C", "virtual"].into_iter(), &server));
}

struct Stop {
    socket: Mutex<Option<OwnedFd>>,
    stopped: AtomicBool,
    wake: UnixStream,
    paint: Mutex<Option<Option<Poster>>>,
    emergency: AtomicBool,
}
impl Stop {
    fn attach(&self, connection: &impl AsFd) -> Result<()> {
        let mut socket = self.socket.lock().unwrap();
        ensure!(
            !self.stopped.load(Ordering::Acquire),
            "privacy curtain cancelled"
        );
        *socket = Some(connection.as_fd().try_clone_to_owned()?);
        Ok(())
    }

    fn dismiss(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Some(socket) = self.socket.lock().unwrap().take() {
            // SAFETY: this is our duplicate of the private display connection.
            // Interrupt an in-progress reply and retire all server-side surfaces.
            unsafe { libc::shutdown(socket.as_raw_fd(), libc::SHUT_RDWR) };
        }
        let _ = self.wake.shutdown(std::net::Shutdown::Write);
    }
}

/// Block until an event or a dismissal. No timer is needed for a static cover.
enum Event {
    Display,
    Paint(Option<Poster>),
    Stop,
}
fn wait(display: &impl AsFd, mut wake: &UnixStream, stop: &Stop) -> Result<Event> {
    use std::io::Read;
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
            if fds[1].revents == 0 {
                return Ok(Event::Display);
            }
            if wake.read(&mut [0])? == 0 {
                return Ok(Event::Stop);
            }
            return Ok(Event::Paint(stop.paint.lock().unwrap().take().flatten()));
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error.into());
        }
    }
}

pub struct CurtainHandle {
    hint: String,
    coverage: Coverage,
    stop: Arc<Stop>,
    worker: JoinHandle<()>,
}

impl Drop for CurtainHandle {
    fn drop(&mut self) {
        self.stop.dismiss();
        // The worker retains its connection until exit. A blocked connect has
        // no surfaces and cannot pass attach after cancellation.
    }
}

struct Ready {
    setup: Option<std::sync::MutexGuard<'static, ()>>,
    sender: Option<mpsc::SyncSender<Result<Coverage>>>,
    coverage: Coverage,
    captured: String,
}

impl Ready {
    fn plan(&mut self, live: &[&str]) -> Result<Vec<MonitorRect>> {
        let (total, targets) = targets(&self.captured, live)?;
        self.coverage = Coverage {
            total,
            covered: targets.len() as u32,
        };
        Ok(targets)
    }

    fn mapped(&mut self) -> Result<()> {
        self.setup.take();
        self.sender
            .take()
            .context("privacy window already mapped")?
            .send(Ok(self.coverage))?;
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

    pub fn signal_stop(&self) {
        self.stop.dismiss();
    }

    pub fn needs_retry(&self) -> bool {
        self.worker.is_finished() || self.stop.stopped.load(Ordering::Acquire)
    }

    pub fn dismiss_signal(&self) -> Option<impl Fn() + Send + 'static> {
        let stop = self.stop.clone();
        Some(move || {
            stop.emergency.store(true, Ordering::Release);
            stop.dismiss();
        })
    }

    pub fn show(spec: CurtainSpec, on_emergency: impl Fn() + Send + 'static) -> Result<Self> {
        Self::show_until(spec, on_emergency, || false)
    }

    pub fn show_until(
        spec: CurtainSpec,
        on_emergency: impl Fn() + Send + 'static,
        cancelled: impl Fn() -> bool,
    ) -> Result<Self> {
        Self::show_with_hint(
            spec,
            on_emergency,
            cancelled,
            "End the stream to dismiss the curtain.".into(),
        )
    }

    pub fn show_with_hint(
        spec: CurtainSpec,
        on_emergency: impl Fn() + Send + 'static,
        cancelled: impl Fn() -> bool,
        hint: String,
    ) -> Result<Self> {
        ensure!(
            spec.mode != PrivacyCurtainMode::Off,
            "privacy curtain is off"
        );
        let poster = poster(spec.mode, spec.poster, hint.clone());
        let mut handle = Self::start(cancelled, on_emergency, move |ready, stop, cancel| {
            // A stalled handshake has no socket we can interrupt. Let retries
            // fail closed instead of accumulating blocked display threads.
            static SETUP: Mutex<()> = Mutex::new(());
            ready.setup = Some(
                SETUP
                    .try_lock()
                    .map_err(|_| anyhow::anyhow!("display setup busy"))?,
            );
            ready.captured = spec.captured_output.unwrap_or_default();
            if desktop::is_wayland() {
                let connection = desktop::connect()?;
                stop.attach(&connection)?;
                wayland::run(connection, poster, ready, cancel, stop)
            } else {
                let (connection, screen) = desktop::x11::connect()?;
                stop.attach(connection.stream())?;
                x11::run(connection, screen, poster, ready, cancel, stop)
            }
        })?;
        handle.hint = hint;
        Ok(handle)
    }

    /// The display worker owns every surface. Wake it on the existing
    /// dismissal socket and coalesce updates while it is painting.
    pub fn repaint(&self, mode: PrivacyCurtainMode, image: Option<PosterBitmap>) {
        use std::io::Write;
        let mut slot = self.stop.paint.lock().unwrap();
        if slot
            .replace(poster(mode, image, self.hint.clone()))
            .is_none()
        {
            let _ = (&self.stop.wake).write(&[1]);
        }
    }

    fn start(
        cancelled: impl Fn() -> bool,
        on_emergency: impl Fn() + Send + 'static,
        run: impl FnOnce(&mut Ready, &Stop, &UnixStream) -> Result<()> + Send + 'static,
    ) -> Result<Self> {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        let (sender, result) = mpsc::sync_channel(1);
        let (wake, cancel) = UnixStream::pair()?;
        let stop = Arc::new(Stop {
            wake,
            paint: Mutex::default(),
            emergency: AtomicBool::new(false),
            stopped: AtomicBool::new(false),
            socket: Mutex::default(),
        });
        let owner = stop.clone();
        let worker = std::thread::Builder::new()
            .name("privacy-curtain".into())
            .spawn(move || {
                let mut ready = Ready {
                    setup: None,
                    sender: Some(sender),
                    coverage: Coverage::default(),
                    captured: String::new(),
                };
                let ended = run(&mut ready, &owner, &cancel);
                owner.dismiss();
                if let Some(waiting) = ready.sender {
                    let _ =
                        waiting.send(ended.and_then(|_| anyhow::bail!("privacy window closed")));
                } else if owner.emergency.load(Ordering::Acquire) {
                    on_emergency();
                }
            })?;
        let mut handle = Self {
            hint: String::new(),
            coverage: Coverage::default(),
            stop,
            worker,
        };
        while !cancelled() && std::time::Instant::now() < deadline {
            match result.recv_timeout(Duration::from_millis(25)) {
                Ok(coverage) => {
                    handle.coverage = coverage?;
                    return Ok(handle);
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
        anyhow::bail!("privacy curtain startup cancelled, failed or timed out")
    }
}

#[test]
fn cancelled_connect_cannot_map_late_windows() {
    let (release, blocked) = mpsc::channel();
    let (done, ended) = mpsc::channel();
    let result = CurtainHandle::start(
        || true,
        || {},
        move |_, stop, _| {
            blocked.recv_timeout(Duration::from_secs(3))?;
            let (socket, _peer) = UnixStream::pair()?;
            done.send(stop.attach(&socket).is_err())?;
            Ok(())
        },
    );
    assert!(result.is_err());
    release.send(()).unwrap();
    assert!(ended.recv_timeout(Duration::from_secs(1)).unwrap());
}

/// Draw the hint after the fitted image, including a dark backing behind
/// the text when the chosen image fills the display.
fn rows(
    poster: &Poster,
    width: u32,
    height: u32,
    mut put: impl FnMut(u32, &[u8]) -> Result<()>,
) -> Result<()> {
    if let Some(image) = &poster.image {
        image_rows(image, width, height, &mut put)?;
    }
    let strip = butterpollo_session::privacy_curtain::hint_strip(&poster.hint, width, height);
    let stride = width as usize * 4;
    for (offset, row) in strip.rchunks_exact(stride).enumerate() {
        put(height - 1 - offset as u32, row)?;
    }
    Ok(())
}

/// Scale a poster once per resize, retaining its aspect ratio. Stream rows
/// to the display's backing store without allocating another full image.
fn image_rows(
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
