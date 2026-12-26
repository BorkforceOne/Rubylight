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
/// A display macOS does not make the main one is tried again less and less often, up to this.
const LONGEST_WATCH: Duration = Duration::from_secs(5);
/// For the helper's answer and the new main display together.
const HELPER_BUDGET: Duration = Duration::from_secs(3);
/// How long a killed helper holds up the display owner before another thread waits for it.
const END_BUDGET: Duration = Duration::from_millis(500);
/// How often a helper that ended by itself is replaced in one stream.
const REPLACEMENTS: u8 = 3;

struct Active {
    target: String,
    /// None when the stream's display was the main one already.
    helper: Option<Helper>,
    /// How often a helper ended by itself.
    ended: u8,
    users: usize,
    /// Dropping it ends the watch.
    _watch: mpsc::Sender<()>,
}

/// Holds a display as the main one until it is dropped.
struct Helper(Option<Child>);

impl Helper {
    /// Runs `command` until it says that it changed the main display.
    fn start(command: &mut Command, until: Instant) -> Result<Self> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .context("could not start the main display helper")?;
        let answers = child.stdout.take();
        // Ends the helper when the rest fails.
        let helper = Self(Some(child));
        let mut answers = answers.context("the helper has no output")?;
        let mut wait = libc::pollfd {
            fd: answers.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let left = until.saturating_duration_since(Instant::now()).as_millis() as i32;
        // SAFETY: `wait` is one live pollfd and its descriptor is open through the call.
        let ready = unsafe { libc::poll(&mut wait, 1, left) };
        ensure!(ready > 0, "the main display helper did not answer in time");
        let mut answer = [0; 256];
        let length = answers.read(&mut answer)?;
        let answer = String::from_utf8_lossy(&answer[..length]);
        ensure!(
            answer.trim() == DONE,
            "the main display helper could not do it: {}",
            answer.trim()
        );
        Ok(helper)
    }

    /// Whether it ended by itself, which undid what it did.
    fn ended(&mut self) -> bool {
        self.0
            .as_mut()
            .is_none_or(|child| !matches!(child.try_wait(), Ok(None)))
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let Some(mut child) = self.0.take() else {
            return;
        };
        let _ = child.kill();
        let until = Instant::now() + END_BUDGET;
        while let Ok(None) = child.try_wait() {
            if Instant::now() >= until {
                tracing::warn!("the main display helper has not ended yet");
                std::thread::spawn(move || child.wait());
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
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
            let mut wait = WATCH;
            while held.recv_timeout(wait) == Err(mpsc::RecvTimeoutError::Timeout) {
                let screen = crate::awake::state();
                // Nobody logs in on a sleeping screen, and nothing here may wake it.
                if screen.asleep {
                    continue;
                }
                let settling = logins.settling(screen.locked, Instant::now());
                if !lost_its_helper(&target) && !settling {
                    continue;
                }
                let target = target.clone();
                match display::on_owner(move || take_back(&target)) {
                    Ok(taken) => {
                        wait = WATCH;
                        if taken {
                            tracing::info!("the main display is the stream's again");
                        }
                    }
                    Err(error) => {
                        // Never given up: a Mac stays locked for hours, and what is in the way passes.
                        wait = (wait * 2).min(LONGEST_WATCH);
                        tracing::debug!(
                            error = format!("{error:#}"),
                            "the main display is not the stream's"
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

/// Whether the helper ended although nobody asked it to, and another one may take over.
fn lost_its_helper(target: &str) -> bool {
    let mut state = crate::lock(&PRIMARY);
    let Some(active) = state.as_mut().filter(|active| active.target == target) else {
        return false;
    };
    active.note_ended() && active.ended <= REPLACEMENTS
}

/// Whether the main display had to be changed. An error when it still is another one.
fn take_back(target: &str) -> Result<bool> {
    match crate::lock(&PRIMARY).as_mut() {
        Some(active) if active.target == target => active.make_main(),
        // The stream may have ended since the watch last looked.
        _ => Ok(false),
    }
}

impl Active {
    fn note_ended(&mut self) -> bool {
        if !self.helper.as_mut().is_some_and(Helper::ended) {
            return false;
        }
        self.helper = None;
        self.ended = self.ended.saturating_add(1);
        tracing::warn!(
            times = self.ended,
            "the main display helper ended by itself"
        );
        true
    }

    fn make_main(&mut self) -> Result<bool> {
        let id = display::monitors()?
            .iter()
            .find(|monitor| monitor.device_id == self.target)
            .context("the stream's display is not on")?
            .core_graphics_id();
        if CGMainDisplayID() == id {
            return Ok(false);
        }
        self.note_ended();
        ensure!(
            self.ended <= REPLACEMENTS,
            "its helper keeps ending by itself"
        );
        // What an earlier one did is undone already.
        self.helper = None;
        let until = Instant::now() + HELPER_BUDGET;
        let mut command = Command::new(std::env::current_exe()?);
        command.args(["--hold-main-display", &id.to_string()]);
        self.helper = Some(Helper::start(&mut command, until)?);
        while CGMainDisplayID() != id {
            // Another program holds the main display, or macOS is slow.
            ensure!(
                Instant::now() < until,
                "macOS has not made it the main display yet"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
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
                    ended: 0,
                    users: 1,
                    _watch: watch(target.clone()),
                };
                // The stream shows this display all the same, and the watch tries again.
                if let Err(error) = active.make_main() {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        "the stream's display is not the main one"
                    );
                }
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
        display::on_owner(move || {
            ensure!(
                display::monitors()?.iter().any(|m| m.device_id == target),
                "the stream's display is not on"
            );
            // As at the start: the stream goes on with another main display.
            Ok(take_back(&target).unwrap_or_else(|error| {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "the stream's display is not the main one"
                );
                false
            }))
        })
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

    fn helper(script: &str, budget: Duration) -> Result<Helper> {
        let mut command = Command::new("/bin/sh");
        Helper::start(command.args(["-c", script]), Instant::now() + budget)
    }

    #[test]
    fn a_helper_lives_until_it_is_dropped() {
        let mut held = helper("echo done; exec cat", SETTLE).unwrap();
        assert!(!held.ended());
        let pid = held.0.as_ref().unwrap().id() as i32;
        drop(held);
        // SAFETY: signal 0 only asks whether the process is there.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
    }

    #[test]
    fn a_helper_that_ends_by_itself_is_noticed() {
        let mut held = helper("echo done", SETTLE).unwrap();
        let until = Instant::now() + SETTLE;
        while !held.ended() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_helper_that_keeps_ending_is_given_up() {
        let mut active = Active {
            target: "stream".into(),
            helper: None,
            ended: 0,
            users: 1,
            _watch: mpsc::channel().0,
        };
        assert!(!active.note_ended());
        for times in 1..=REPLACEMENTS + 1 {
            active.helper = Some(helper("echo done", SETTLE).unwrap());
            let until = Instant::now() + SETTLE;
            while !active.note_ended() {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(active.ended, times);
            assert!(!active.note_ended(), "each end counts once");
        }
        assert!(active.ended > REPLACEMENTS);
    }

    #[test]
    fn a_helper_that_refuses_ends_or_hangs_is_an_error_in_time() {
        let error = |script, budget| helper(script, budget).err().unwrap().to_string();
        assert!(error("echo the display is not on; exec cat", SETTLE).contains("is not on"));
        assert!(error("exit 1", SETTLE).contains("could not do it"));
        let began = Instant::now();
        assert!(error("exec sleep 60", Duration::from_millis(100)).contains("in time"));
        assert!(began.elapsed() < SETTLE);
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
