//! A stream may choose the main display while keeping the desktop's relative placement.
//!
//! A process that changes the arrangement never again sees displays come and go: macOS then shows it
//! a snapshot from each change it makes. The host has to see its virtual displays, so a helper
//! process (`--hold-main-display ID`) makes the change. macOS undoes it when the helper ends, and
//! the helper ends with the host, even after a crash.

use crate::display;
use anyhow::{Context, Result, ensure};
use butterpollo_media_policy::topology::Position;
use objc2_core_graphics::{
    CGBeginDisplayConfiguration, CGCancelDisplayConfiguration, CGCompleteDisplayConfiguration,
    CGConfigureDisplayOrigin, CGConfigureOption, CGDisplayBounds, CGDisplayConfigRef,
    CGDisplayMirrorsDisplay, CGError, CGMainDisplayID,
};
use std::{
    io::Read,
    os::fd::AsRawFd,
    process::{Child, Command, Stdio},
    ptr,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const WATCH: Duration = Duration::from_millis(250);
/// How long after a login or the stream's start macOS may still put its own arrangement back.
const SETTLE: Duration = Duration::from_secs(10);
const HELPER_BUDGET: Duration = Duration::from_secs(2);

struct Active {
    target: String,
    /// None when the stream's display was the main one already.
    helper: Option<Helper>,
    users: usize,
    /// Dropping it ends the watch.
    _watch: mpsc::Sender<()>,
}

/// Holds a display as the main one until it is dropped.
struct Helper(Child);

impl Helper {
    fn start(display: u32) -> Result<Self> {
        let mut helper = Self(
            Command::new(std::env::current_exe()?)
                .args(["--hold-main-display", &display.to_string()])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .context("could not start the main display helper")?,
        );
        let mut answers = helper.0.stdout.take().context("the helper has no output")?;
        let mut wait = libc::pollfd {
            fd: answers.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `wait` is one live pollfd and its descriptor is open through the call.
        let ready = unsafe { libc::poll(&mut wait, 1, HELPER_BUDGET.as_millis() as i32) };
        ensure!(ready > 0, "the main display helper did not answer in time");
        let mut answer = [0; 256];
        let length = answers.read(&mut answer)?;
        let answer = String::from_utf8_lossy(&answer[..length]);
        ensure!(
            answer.trim() == DONE,
            "macOS could not change the main display: {}",
            answer.trim()
        );
        let until = Instant::now() + HELPER_BUDGET;
        while CGMainDisplayID() != display {
            if Instant::now() >= until {
                // Another program holds the main display, or macOS is slow. The stream starts all
                // the same, and the watch tries again.
                tracing::warn!("macOS has not made the stream's display the main one yet");
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(helper)
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const DONE: &str = "done";

/// The helper process: makes `display` the main one until the host closes its standard input.
#[allow(clippy::print_stdout)]
pub fn hold_main_display(display: u32) -> Result<()> {
    let made = make_main(display);
    if let Err(error) = made {
        println!("{error:#}");
        return Err(error);
    }
    println!("{DONE}");
    std::io::copy(&mut std::io::stdin(), &mut std::io::sink())?;
    Ok(())
}

/// When a changed main display is macOS's doing. Logging in brings back the arrangement of the
/// user's desktop, which leaves a stream on an empty screen. Later changes are the user's.
struct Logins {
    until: Instant,
}
impl Logins {
    fn settling(&mut self, locked: bool, now: Instant) -> bool {
        if locked {
            self.until = now + SETTLE;
        }
        now < self.until
    }
}

/// Keeps the stream's display the main one through logins.
fn watch(target: String) -> mpsc::Sender<()> {
    let (hold, held) = mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("main-display".into())
        .spawn(move || {
            let mut logins = Logins {
                until: Instant::now() + SETTLE,
            };
            while held.recv_timeout(WATCH) == Err(mpsc::RecvTimeoutError::Timeout) {
                let screen = crate::awake::state();
                // Nobody logs in on a sleeping screen, and nothing here may wake it.
                if !logins.settling(screen.locked, Instant::now()) || screen.asleep {
                    continue;
                }
                let target = target.clone();
                match display::on_owner(move || take_back(&target)) {
                    Ok(true) => {
                        tracing::info!("macOS moved the main display; it is the stream's again")
                    }
                    Ok(false) => {}
                    Err(error) => {
                        tracing::debug!(
                            error = format!("{error:#}"),
                            "the main display was not checked"
                        );
                    }
                }
            }
        });
    if let Err(error) = spawned {
        tracing::warn!(%error, "the main display is not kept through a login");
    }
    hold
}

fn take_back(target: &str) -> Result<bool> {
    match crate::lock(&PRIMARY).as_mut() {
        Some(active) if active.target == target => active.make_main(),
        // The stream may have ended since the watch last looked.
        _ => Ok(false),
    }
}

impl Active {
    fn make_main(&mut self) -> Result<bool> {
        let id = display::monitors()?
            .iter()
            .find(|monitor| monitor.device_id == self.target)
            .context("the stream's display is not on")?
            .core_graphics_id();
        if CGMainDisplayID() == id {
            return Ok(false);
        }
        // What an earlier one did is undone already.
        self.helper = None;
        self.helper = Some(Helper::start(id)?);
        Ok(true)
    }
}

// All changes run on the display owner, along with virtual display creation and removal.
static PRIMARY: Mutex<Option<Active>> = Mutex::new(None);
static HELD: AtomicBool = AtomicBool::new(false);

pub(super) fn held() -> bool {
    HELD.load(Ordering::Acquire)
}

pub(super) struct Primary {
    target: Option<String>,
}

impl Primary {
    pub fn acquire(output: &str) -> Result<Option<Self>> {
        let output = output.to_owned();
        display::on_owner(move || {
            let target = display::monitors()?
                .into_iter()
                .find(|m| m.matches(&output))
                .context("the stream's display is not on")?
                .device_id;
            let mut state = crate::lock(&PRIMARY);
            if let Some(active) = state.as_mut() {
                if active.target != target {
                    return Ok(None);
                }
                active.users += 1;
            } else {
                let mut active = Active {
                    target: target.clone(),
                    helper: None,
                    users: 1,
                    _watch: watch(target.clone()),
                };
                active.make_main()?;
                *state = Some(active);
                HELD.store(true, Ordering::Release);
            }
            Ok(Some(Self {
                target: Some(target),
            }))
        })
    }

    pub fn reapply(&self) -> Result<bool> {
        let Some(target) = self.target.clone() else {
            return Ok(false);
        };
        display::on_owner(move || take_back(&target))
    }

    pub fn end(mut self, remains: impl Send + 'static) {
        self.release(remains);
    }

    fn release(&mut self, remains: impl Send + 'static) {
        if let Some(target) = self.target.take() {
            display::post_on_owner(move || {
                restore(&target);
                // If this is the last lease of a virtual display, remove it after the change.
                drop(remains);
            });
        }
    }
}

impl Drop for Primary {
    fn drop(&mut self) {
        self.release(());
    }
}

/// Ends the last user's helper. macOS brings the previous main display back, or keeps the one the
/// user chose meanwhile.
fn restore(target: &str) {
    let mut state = crate::lock(&PRIMARY);
    let Some(active) = state.as_mut().filter(|active| active.target == target) else {
        return;
    };
    active.users -= 1;
    if active.users == 0 {
        *state = None;
        HELD.store(false, Ordering::Release);
    }
}

fn relative_to(origin: Position, main: Position) -> Result<Position> {
    Ok(Position {
        x: origin
            .x
            .checked_sub(main.x)
            .context("display position overflow")?,
        y: origin
            .y
            .checked_sub(main.y)
            .context("display position overflow")?,
    })
}

/// Works on every display macOS has on: this runs in the helper, which owns no virtual display.
fn make_main(main: u32) -> Result<()> {
    let displays = crate::cg::display_ids(false)?;
    ensure!(displays.contains(&main), "the display is not on");
    ensure!(
        CGDisplayMirrorsDisplay(main) == 0,
        "A mirrored display cannot be made the main display"
    );
    let position = |display| {
        let origin = CGDisplayBounds(display).origin;
        Position {
            x: origin.x as i32,
            y: origin.y as i32,
        }
    };
    let origin = position(main);
    let positions = displays
        .into_iter()
        .filter(|&display| CGDisplayMirrorsDisplay(display) == 0)
        .map(|display| Ok((display, relative_to(position(display), origin)?)))
        .collect::<Result<Vec<_>>>()?;
    let mut transaction: CGDisplayConfigRef = ptr::null_mut();
    // SAFETY: A writable out pointer is provided. CoreGraphics owns the transaction until
    // it is passed to Complete or Cancel exactly once.
    let begin = unsafe { CGBeginDisplayConfiguration(&mut transaction) };
    ensure!(
        begin == CGError::Success && !transaction.is_null(),
        "macOS could not start the display configuration ({})",
        begin.0
    );
    for (display, position) in positions {
        // SAFETY: The transaction is valid and the coordinates are in CoreGraphics display space.
        let set = unsafe { CGConfigureDisplayOrigin(transaction, display, position.x, position.y) };
        if set != CGError::Success {
            // SAFETY: The pending transaction has not yet been completed or cancelled.
            unsafe { CGCancelDisplayConfiguration(transaction) };
            anyhow::bail!("macOS could not set the display origin ({})", set.0);
        }
    }
    // SAFETY: This is the live transaction. Complete consumes it even when the request fails.
    let completed =
        unsafe { CGCompleteDisplayConfiguration(transaction, CGConfigureOption::ForAppOnly) };
    ensure!(
        completed == CGError::Success,
        "macOS could not change the main display ({})",
        completed.0
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_login_or_the_start_takes_the_main_display_back() {
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let mut logins = Logins {
            until: start + SETTLE,
        };
        assert!(logins.settling(false, after(9)));
        // The user made another display the main one.
        assert!(!logins.settling(false, after(11)));
        assert!(logins.settling(true, after(500)));
        assert!(logins.settling(false, after(509)));
        assert!(!logins.settling(false, after(510)));
    }

    #[test]
    fn making_a_display_main_rebases_origins_without_reordering() {
        let positions = [
            Position { x: -1280, y: 120 },
            Position { x: 0, y: 0 },
            Position { x: 2560, y: -180 },
        ];
        let shifted = positions.map(|position| relative_to(position, positions[2]).unwrap());
        assert_eq!(
            shifted,
            [
                Position { x: -3840, y: 300 },
                Position { x: -2560, y: 180 },
                Position { x: 0, y: 0 }
            ]
        );
        assert_eq!(
            shifted.map(|position| relative_to(position, shifted[1]).unwrap()),
            positions
        );
    }
}
