//! Local PIN and Work questions. SDL owns the main thread of a short-lived
//! helper. Each request gets a fresh private socket and a cancellable slot.
mod sdl;
mod work;

use anyhow::{Context, Result, ensure};
use butterpollo_session::pairing_popup::{POPUP_TIMEOUT, PinPopupState, PopupOutcome};
use std::{
    env,
    os::{
        fd::{AsFd, OwnedFd},
        unix::{fs::MetadataExt, net::UnixDatagram, process::CommandExt},
    },
    process::{Command, Stdio},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

fn active() -> MutexGuard<'static, Option<Arc<str>>> {
    static ACTIVE: Mutex<Option<Arc<str>>> = Mutex::new(None);
    ACTIVE.lock().unwrap_or_else(|e| e.into_inner())
}

fn video_driver() -> Option<&'static str> {
    if env::var_os("WAYLAND_DISPLAY").is_some_and(|s| !s.is_empty()) {
        Some("wayland")
    } else if env::var("DISPLAY").is_ok_and(|s| s.starts_with(':') || s.starts_with("unix:")) {
        Some("x11")
    } else {
        None
    }
}

pub fn interactive_session() -> bool {
    video_driver().is_some()
        && !crate::process::console_moved_on()
        && crate::input::agent::check_desktop().is_ok()
}

pub fn dismiss(request_id: Option<&str>) {
    let mut slot = active();
    if request_id.is_none() || slot.as_deref() == request_id {
        *slot = None;
    }
}

// Even reopening the same request invalidates its previous helper.
fn current(id: &Arc<str>) -> bool {
    active()
        .as_ref()
        .is_some_and(|other| Arc::ptr_eq(id, other))
}

fn finish(id: &Arc<str>) -> bool {
    active().take_if(|other| Arc::ptr_eq(id, other)).is_some()
}

pub fn show(
    request_id: String,
    device_name: String,
    source: String,
    timeout: Duration,
    on_done: impl FnOnce(PopupOutcome) + Send + 'static,
) {
    let id: Arc<str> = request_id.into();
    *active() = Some(id.clone());
    let worker = id.clone();
    let deadline = Instant::now() + timeout.min(POPUP_TIMEOUT);
    let result = std::thread::Builder::new()
        .name("pairing-popup".into())
        .spawn(move || {
            let outcome =
                prompt(&worker, &device_name, &source, deadline).unwrap_or_else(|error| {
                    tracing::warn!(%error, "PIN prompt unavailable, use the web console");
                    PopupOutcome::Cancelled
                });
            if finish(&worker) {
                on_done(outcome);
            }
        });
    if let Err(error) = result {
        finish(&id);
        tracing::warn!(%error, "could not start the PIN prompt");
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum Question {
    Pin(String, String, u64),
    Work { question: String, body: String },
}

/// Only stable helper support is advertised to browser visitors. The
/// grant prompt checks the current seat, keyboard and pending PIN at use.
pub fn supports_approval() -> bool {
    video_driver().is_some() && sdl::available()
}

pub(crate) fn approval_available() -> bool {
    active().is_none() && supports_approval()
}

pub(crate) fn confirm(question: &str, body: &str, current: impl Fn() -> bool) -> Result<bool> {
    let ask = Question::Work {
        question: question.to_owned(),
        body: body.to_owned(),
    };
    Ok(exchange(&ask, || current() && active().is_none())?.as_deref() == Some(b"allow"))
}

fn prompt(id: &Arc<str>, name: &str, source: &str, deadline: Instant) -> Result<PopupOutcome> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Ok(PopupOutcome::TimedOut);
    }
    let label = |s: &str| {
        s.chars()
            .filter(|c| !c.is_control())
            .take(64)
            .collect::<String>()
    };
    let ask = Question::Pin(label(name), label(source), remaining.as_millis() as u64);
    let response = exchange(&ask, || {
        current(id) && Instant::now() < deadline && !crate::workstation::approval::showing()
    })?;
    if Instant::now() >= deadline {
        return Ok(PopupOutcome::TimedOut);
    }
    Ok(match response.as_deref().unwrap_or_default() {
        b"deny" => PopupOutcome::Denied,
        b"time" => PopupOutcome::TimedOut,
        pin if pin.len() == 4 && pin.iter().all(u8::is_ascii_digit) => {
            PopupOutcome::Approved(std::str::from_utf8(pin)?.to_owned())
        }
        _ => PopupOutcome::Cancelled,
    })
}

const MAX_QUESTION: usize = 4096;

fn exchange(ask: &Question, current: impl Fn() -> bool) -> Result<Option<Vec<u8>>> {
    if !current() || !interactive_session() {
        return Ok(None);
    }
    let (parent, child) = UnixDatagram::pair()?;
    let encoded = serde_json::to_vec(ask)?;
    ensure!(encoded.len() <= MAX_QUESTION);
    parent.send(&encoded)?;
    parent.set_nonblocking(true)?;
    if !current() {
        return Ok(None);
    }
    let mut child = helper_command(child)?.spawn()?;
    let status = loop {
        if !current()
            || crate::process::console_moved_on()
            || rubylight_linux_desktop::gamescope::reserved()
        {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(50)),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.into());
            }
        }
    };
    ensure!(
        status.success(),
        "check the active graphical login and SDL3 runtime"
    );
    let mut reply = [0; 6];
    let len = parent.recv(&mut reply)?;
    Ok((interactive_session() && current()).then(|| reply[..len].to_vec()))
}

fn helper_command(child: UnixDatagram) -> Result<Command> {
    let video = video_driver().context("no local display")?;
    let mut command = Command::new("/proc/self/exe");
    command
        .arg("--pairing-popup")
        .stdin(Stdio::from(OwnedFd::from(child)))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_clear()
        .envs(
            [
                "XDG_RUNTIME_DIR",
                "XDG_SESSION_ID",
                "XDG_SESSION_TYPE",
                "DBUS_SYSTEM_BUS_ADDRESS",
                "DBUS_SESSION_BUS_ADDRESS",
                "HOME",
                "LANG",
                "DISPLAY",
                "XAUTHORITY",
                "WAYLAND_DISPLAY",
                "LIBGL_ALWAYS_SOFTWARE",
            ]
            .into_iter()
            .filter_map(|k| env::var_os(k).map(|v| (k, v))),
        )
        .env("SDL_VIDEO_DRIVER", video)
        .env("SDL_TOUCH_MOUSE_EVENTS", "0")
        .env("SDL_VIDEO_ALLOW_SCREENSAVER", "1");
    // Use the native X11 framebuffer. Wayland has no SDL window framebuffer
    // and needs the compositor-compatible renderer selected by SDL.
    if video == "x11" {
        command
            .env("SDL_RENDER_DRIVER", "software")
            .env("SDL_FRAMEBUFFER_ACCELERATION", "0");
    }
    // SAFETY: between fork and exec, only mark non-standard descriptors
    // close-on-exec. This also covers any inherited from third-party libraries.
    unsafe {
        command.pre_exec(|| {
            if libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ) < 0
            {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(command)
}

/// Early Linux host entry point, before normal host configuration or logging.
pub fn run_helper() -> i32 {
    i32::from(helper().is_err())
}

fn helper() -> Result<()> {
    let fd = std::io::stdin().as_fd().try_clone_to_owned()?;
    let peer = crate::ipc::credentials(&fd)?;
    // SAFETY: tie our lifetime to the spawning thread before verifying that
    // the parent still exists. Do not write a core containing typed digits.
    unsafe {
        ensure!(libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == 0);
        ensure!(peer.pid == libc::getppid() && peer.uid == libc::geteuid());
        ensure!(libc::prctl(libc::PR_SET_DUMPABLE, 0) == 0);
    }
    let own = std::fs::metadata("/proc/self/exe")?;
    let host = std::fs::metadata(format!("/proc/{}/exe", peer.pid))?;
    ensure!((host.dev(), host.ino()) == (own.dev(), own.ino()));
    let socket = UnixDatagram::from(fd);
    socket.set_nonblocking(true)?;
    let mut data = [0; MAX_QUESTION + 1];
    let len = socket.recv(&mut data)?;
    ensure!(len <= MAX_QUESTION && interactive_session());
    let (name, source, millis) = match serde_json::from_slice(&data[..len])? {
        Question::Pin(name, source, millis) => (name, source, millis),
        Question::Work { question, body } => {
            let approved = work::confirm(&question, &body)?;
            socket.send(if approved { b"allow" } else { b"deny" })?;
            return Ok(());
        }
    };
    let mut state = PinPopupState::new(
        "",
        name,
        source,
        Instant::now(),
        Duration::from_millis(millis).min(POPUP_TIMEOUT),
    );
    let outcome = sdl::run(&mut state)?;
    socket.send(match &outcome {
        PopupOutcome::Approved(pin) => pin.as_bytes(),
        PopupOutcome::Denied => b"deny",
        PopupOutcome::TimedOut => b"time",
        PopupOutcome::Cancelled => b"cancel",
    })?;
    Ok(())
}

#[test]
fn stale_completion_and_unrelated_dismissal_leave_the_replacement_open() {
    let old: Arc<str> = "request".into();
    let new: Arc<str> = "request".into();
    *active() = Some(new.clone());
    dismiss(Some("other"));
    assert!(!finish(&old));
    assert!(current(&new));
    dismiss(Some("request"));
    assert!(!finish(&new));
}
