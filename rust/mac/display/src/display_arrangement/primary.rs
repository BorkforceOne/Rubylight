//! A stream may choose the main display while keeping the desktop's relative placement.
//!
//! A helper process (`--hold-main-display ID`, see `helper.rs`) makes the change. macOS undoes it
//! when the helper ends, and the helper ends with the host, even after a crash.

use crate::{
    display,
    helper::{self, Helper},
};
use anyhow::{Context, Result, ensure};
use butterpollo_media_policy::topology::Position;
use objc2_core_graphics::{
    CGConfigureDisplayOrigin, CGConfigureOption, CGDisplayBounds, CGDisplayMirrorsDisplay, CGError,
    CGMainDisplayID,
};
use std::{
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
/// macOS sometimes accepts the change and never makes it, seen when a stream starts right after
/// another one. A new helper then gets it at once, so it is asked again after this long.
const ATTEMPT: Duration = Duration::from_secs(1);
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

/// The helper process: makes `display` the main one until the host closes its standard input.
pub fn hold_main_display(display: u32) -> Result<()> {
    helper::answer(make_main(display))?;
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

/// After a helper dies, a transient failure must not consume the only
/// notification. Stop retrying if the user picks a different main display.
#[derive(Default)]
struct Repair {
    previous: Option<u32>,
    attempts: u8,
}

impl Repair {
    fn needed(&mut self, lost: bool, main: u32) -> bool {
        if lost {
            self.previous = Some(main);
            self.attempts = REPLACEMENTS;
        }
        if self.previous != Some(main) || self.attempts == 0 {
            self.previous = None;
            return false;
        }
        self.attempts -= 1;
        true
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
            let mut repair = Repair::default();
            while held.recv_timeout(wait) == Err(mpsc::RecvTimeoutError::Timeout) {
                let screen = crate::awake::state();
                // Nobody logs in on a sleeping screen, and nothing here may wake it.
                if screen.asleep {
                    continue;
                }
                let settling = logins.settling(screen.locked, Instant::now());
                if !repair.needed(lost_its_helper(&target), CGMainDisplayID()) && !settling {
                    continue;
                }
                let target = target.clone();
                match display::on_owner(move || take_back(&target)) {
                    Ok(taken) => {
                        repair = Repair::default();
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
        let until = Instant::now() + HELPER_BUDGET;
        ask(
            until,
            ATTEMPT,
            || {
                // Ends the earlier one first: macOS undoes what it did.
                self.helper = None;
                self.helper = Some(Helper::of_host("--hold-main-display", &[id], until)?);
                Ok(())
            },
            || CGMainDisplayID() == id,
        )?;
        Ok(true)
    }
}

/// Starts a change and waits for it, and starts it again every `attempt` until `until`.
fn ask(
    until: Instant,
    attempt: Duration,
    mut start: impl FnMut() -> Result<()>,
    made: impl Fn() -> bool,
) -> Result<()> {
    loop {
        start()?;
        let again = (Instant::now() + attempt).min(until);
        while !made() {
            let now = Instant::now();
            // Another program holds the main display, or macOS is slow.
            ensure!(now < until, "macOS has not made it the main display yet");
            if now >= again {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if made() {
            return Ok(());
        }
        tracing::info!("macOS did not change the main display; asking again");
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
    helper::configure(CGConfigureOption::ForAppOnly, |transaction| {
        for (display, Position { x, y }) in positions {
            // SAFETY: The transaction is live, and these are CoreGraphics display coordinates.
            let set = unsafe { CGConfigureDisplayOrigin(transaction, display, x, y) };
            if set != CGError::Success {
                return set;
            }
        }
        CGError::Success
    })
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
            active.helper = Some(helper::script("echo done", SETTLE).unwrap());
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
    fn a_change_macos_dropped_is_asked_for_again_in_the_same_budget() {
        let asked = std::cell::Cell::new(0);
        let start = || {
            asked.set(asked.get() + 1);
            Ok(())
        };
        let soon = Duration::from_millis(20);
        ask(Instant::now() + SETTLE, soon, start, || asked.get() == 2).unwrap();
        assert_eq!(asked.get(), 2);

        // One that works is asked for once.
        asked.set(0);
        ask(Instant::now() + SETTLE, soon, start, || true).unwrap();
        assert_eq!(asked.get(), 1);

        let began = Instant::now();
        assert!(ask(began + soon * 3, soon, start, || false).is_err());
        assert!(began.elapsed() < SETTLE);
    }

    #[test]
    fn lost_helper_retries_until_success_change_or_exhaustion() {
        let mut repair = Repair::default();
        assert!(repair.needed(true, 1));
        // Enumeration failed after the only notification.
        assert!(repair.needed(false, 1));
        repair = Repair::default();
        assert!(!repair.needed(false, 1));
        assert!(repair.needed(true, 1));
        assert!(!repair.needed(false, 2));
        assert!(!repair.needed(false, 1));
        for turn in 0..REPLACEMENTS {
            assert!(repair.needed(turn == 0, 1));
        }
        assert!(!repair.needed(false, 1));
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
