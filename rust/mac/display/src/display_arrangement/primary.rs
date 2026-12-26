//! A stream may choose the main display while keeping the desktop's relative placement.

use crate::display::{self, Monitor, Snapshot};
use anyhow::{Context, Result, ensure};
use butterpollo_media_policy::topology::Position;
use objc2_core_graphics::{
    CGBeginDisplayConfiguration, CGCancelDisplayConfiguration, CGCompleteDisplayConfiguration,
    CGConfigureDisplayOrigin, CGConfigureOption, CGDisplayConfigRef, CGDisplayMirrorsDisplay,
    CGError, CGMainDisplayID,
};
use std::{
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

struct Active {
    target: String,
    previous: Option<String>,
    users: usize,
    /// Dropping it ends the watch.
    _watch: mpsc::Sender<()>,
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
    // The stream may have ended since the watch last looked.
    if !crate::lock(&PRIMARY)
        .as_ref()
        .is_some_and(|active| active.target == target)
    {
        return Ok(false);
    }
    look_again();
    let monitors = display::monitors()?;
    let target = monitors
        .iter()
        .find(|monitor| monitor.device_id == target)
        .context("the stream's display is not on")?;
    make_main(&monitors, target)
}

// All mutations run on the display owner, along with virtual display creation and removal.
static PRIMARY: Mutex<Option<Active>> = Mutex::new(None);
static HELD: AtomicBool = AtomicBool::new(false);

pub(super) fn held() -> bool {
    HELD.load(Ordering::Acquire)
}

pub(super) struct Primary {
    target: Option<String>,
}

impl Primary {
    pub fn acquire(output: &str, original: Option<Snapshot>) -> Result<Option<Self>> {
        let output = output.to_owned();
        display::on_owner(move || {
            look_again();
            let monitors = display::monitors()?;
            let target = monitors
                .iter()
                .find(|m| m.matches(&output))
                .context("the stream's display is not on")?;
            let mut state = crate::lock(&PRIMARY);
            if let Some(active) = state.as_mut() {
                if active.target != target.device_id {
                    return Ok(None);
                }
                active.users += 1;
            } else {
                let mut previous = monitors
                    .iter()
                    .find(|m| m.primary)
                    .map(|m| m.device_id.clone());
                if previous.as_ref() == Some(&target.device_id) {
                    previous = original.and_then(|snapshot| {
                        snapshot
                            .nodes
                            .into_iter()
                            .find(|node| node.active && node.primary)
                            .filter(|node| node.device_id != target.device_id)
                            .map(|node| node.device_id)
                    });
                }
                make_main(&monitors, target)?;
                *state = Some(Active {
                    target: target.device_id.clone(),
                    previous,
                    users: 1,
                    _watch: watch(target.device_id.clone()),
                });
                HELD.store(true, Ordering::Release);
            }
            Ok(Some(Self {
                target: Some(target.device_id.clone()),
            }))
        })
    }

    pub fn reapply(&self) -> Result<bool> {
        let Some(target) = self.target.clone() else {
            return Ok(false);
        };
        display::on_owner(move || {
            look_again();
            let monitors = display::monitors()?;
            let target = monitors
                .iter()
                .find(|monitor| monitor.device_id == target)
                .context("the stream's display is not on")?;
            make_main(&monitors, target)
        })
    }

    pub fn end(mut self, remains: impl Send + 'static) {
        if let Some(target) = self.target.take() {
            display::post_on_owner(move || {
                if let Err(error) = restore(&target) {
                    tracing::warn!(%error, "macOS could not restore the previous main display");
                }
                // If this is the last lease of a virtual display, remove it after the transaction.
                drop(remains);
            });
        }
    }
}

impl Drop for Primary {
    fn drop(&mut self) {
        if let Some(target) = self.target.take() {
            display::post_on_owner(move || {
                if let Err(error) = restore(&target) {
                    tracing::warn!(%error, "macOS could not restore the previous main display");
                }
            });
        }
    }
}

fn restore(target: &str) -> Result<()> {
    let mut state = crate::lock(&PRIMARY);
    let Some(active) = state.as_mut().filter(|active| active.target == target) else {
        return Ok(());
    };
    active.users -= 1;
    if active.users > 0 {
        return Ok(());
    }
    let previous = state.take().and_then(|active| active.previous);
    HELD.store(false, Ordering::Release);
    if let Some(previous) = previous {
        look_again();
        let monitors = display::monitors()?;
        // Respect a main-display change the user made after the stream's last transaction.
        if monitors.iter().any(|m| m.primary && m.device_id == target)
            && let Some(previous) = monitors.iter().find(|m| m.device_id == previous)
        {
            make_main(&monitors, previous)?;
        }
    }
    Ok(())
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

fn make_main(monitors: &[Monitor], main: &Monitor) -> Result<bool> {
    let id = main.core_graphics_id();
    if CGMainDisplayID() == id {
        return Ok(false);
    }
    ensure!(
        CGDisplayMirrorsDisplay(id) == 0,
        "A mirrored display cannot be made the main display"
    );
    let (x, y) = main.position();
    let main = Position { x, y };
    let positions = monitors
        .iter()
        .map(|monitor| (monitor.core_graphics_id(), monitor.position()))
        .filter(|&(display, _)| CGDisplayMirrorsDisplay(display) == 0)
        .map(|(display, (x, y))| Ok((display, relative_to(Position { x, y }, main)?)))
        .collect::<Result<Vec<_>>>()?;
    let transaction = begin()?;
    for (display, position) in positions {
        // SAFETY: The transaction is valid and the coordinates are in CoreGraphics display space.
        let set = unsafe { CGConfigureDisplayOrigin(transaction, display, position.x, position.y) };
        if set != CGError::Success {
            // SAFETY: The pending transaction has not yet been completed or cancelled.
            unsafe { CGCancelDisplayConfiguration(transaction) };
            anyhow::bail!("macOS could not set the display origin ({})", set.0);
        }
    }
    complete(transaction)?;
    Ok(true)
}

fn begin() -> Result<CGDisplayConfigRef> {
    let mut transaction: CGDisplayConfigRef = ptr::null_mut();
    // SAFETY: A writable out pointer is provided. CoreGraphics owns the transaction until
    // it is passed to Complete or Cancel exactly once.
    let begin = unsafe { CGBeginDisplayConfiguration(&mut transaction) };
    ensure!(
        begin == CGError::Success && !transaction.is_null(),
        "macOS could not start the display configuration ({})",
        begin.0
    );
    Ok(transaction)
}

/// Applies a transaction from [`begin`]. macOS undoes it when this process ends, even by a crash.
fn complete(transaction: CGDisplayConfigRef) -> Result<()> {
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

/// Makes this process see the arrangement as it is. After it changed something itself, macOS
/// goes on showing it that until its next transaction, which may be empty.
fn look_again() {
    if let Err(error) = begin().and_then(complete) {
        tracing::debug!(
            error = format!("{error:#}"),
            "the display arrangement may be an older one"
        );
    }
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
