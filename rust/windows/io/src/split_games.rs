//! Two windowed games on one streamed Windows display. Runs inside the
//! host's interactive user helper, in the same job as the stream's games.
use crate::{
    os_helpers::active_displays_gdi,
    process::{self, Process, Target},
    window_placement::{Candidate, MOVE_LIMIT, move_window, rect_of, windows_of},
    workstation::identity::ApprovedExecutable,
};
use anyhow::{Context, Result, ensure};
use butterpollo_session::{
    background::{ENVIRONMENT, Rect},
    split_games::Pair,
};
use std::{
    collections::BTreeSet,
    path::Path,
    time::{Duration, Instant},
};

mod helper;
pub use helper::{Notices, run, start};

/// A named display may disappear during a mode change. Never substitute
/// another display. By definition the primary has its origin at (0, 0).
fn targets(pair: &Pair, output: &str) -> Option<[Rect; 2]> {
    let (_, area) = active_displays_gdi().into_iter().find(|(name, area)| {
        if output.is_empty() {
            area.left == 0 && area.top == 0
        } else {
            name.eq_ignore_ascii_case(output)
        }
    })?;
    pair.layout.halves(rect_of(area))
}

/// Pin both files and their parent directories through both starts. Each
/// game has its own nested job, so a failed second start cleans up the first
/// and a graceful stop of the outer job still reaches both games' windows.
fn launch(pair: &Pair) -> Result<[Process; 2]> {
    let first = Path::new(&pair.first);
    let second = Path::new(&pair.second);
    let a = ApprovedExecutable::pin(first).context("Cannot open the first game's local .exe")?;
    let b = ApprovedExecutable::pin(second).context("Cannot open the second game's local .exe")?;
    ensure!(!a.same_file(&b), "Choose two different game executables");
    let extras = ENVIRONMENT
        .into_iter()
        .filter(|(key, _)| std::env::var_os(key).is_none())
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
    let start = |path: &Path| {
        Process::spawn(
            path,
            &[],
            path.parent(),
            Target::User { elevated: false },
            &extras,
            false,
        )
    };
    Ok([
        start(first).context("Cannot start the first game")?,
        start(second).context("Cannot start the second game")?,
    ])
}

#[derive(Default)]
struct Tile {
    window: Option<(isize, Rect)>,
    attempts: u32,
    warned_missing: bool,
}

impl Tile {
    fn place(
        &mut self,
        pid: u32,
        windows: &[Candidate],
        target: Rect,
        elapsed: Duration,
        warn: impl Fn(&str),
    ) {
        let Some(main) = windows
            .iter()
            .filter(|window| window.pid == pid)
            .max_by_key(|window| i64::from(window.rect.width) * i64::from(window.rect.height))
        else {
            if self.window.is_none() && !self.warned_missing && elapsed >= Duration::from_secs(60) {
                warn(
                    "No game window appeared. Choose the game's own executable and turn on windowed mode.",
                );
                self.warned_missing = true;
            }
            return;
        };
        // A splash screen can give way to a different game window. Only
        // a new window or display geometry earns another set of attempts.
        let key = (main.window.0 as isize, target);
        if self.window != Some(key) {
            self.window = Some(key);
            self.attempts = 0;
        }
        if main.rect == target && !main.maximized {
            return;
        }
        if self.attempts < MOVE_LIMIT {
            self.attempts += 1;
            move_window(main, target);
        } else if self.attempts == MOVE_LIMIT {
            self.attempts += 1;
            warn("The game did not fit its half of the display. Enable resizable windowed mode.");
        }
    }
}

/// The two process handles keep their PIDs from being reused. Never pick
/// up an unrelated window by name, even if a game has already closed.
fn playing(
    games: &[Process; 2],
    tiles: &mut [Tile; 2],
    halves: Option<[Rect; 2]>,
    elapsed: Duration,
    warn: impl Fn(usize, &str),
) -> Result<bool> {
    let mut running = BTreeSet::new();
    for (index, game) in games.iter().enumerate() {
        if game.exit_code()?.is_none() {
            running.insert(game.pid);
        } else if tiles[index].window.is_none() && !tiles[index].warned_missing {
            warn(
                index,
                "The game closed without opening a window. Choose the game's own executable.",
            );
            tiles[index].warned_missing = true;
        }
    }
    if let Some(halves) = halves {
        let windows = windows_of(&running);
        for (index, game) in games.iter().enumerate() {
            if running.contains(&game.pid) {
                tiles[index].place(game.pid, &windows, halves[index], elapsed, |text| {
                    warn(index, text)
                });
            }
        }
    }
    Ok(!running.is_empty())
}

fn prepare(pair: &Pair, output: &str) -> Result<([Process; 2], [Rect; 2])> {
    pair.validate().map_err(anyhow::Error::msg)?;
    ensure!(
        !process::elevated()?,
        "Split-screen games require a Windows user without elevation"
    );
    let halves = targets(pair, output).context("Cannot find the split-screen display.")?;
    Ok((launch(pair)?, halves))
}

/// Keep each game on its own half, including after the other game closes.
fn watch(
    pair: &Pair,
    output: &str,
    games: [Process; 2],
    initial: [Rect; 2],
    warn: impl Fn(&str),
) -> Result<()> {
    let mut halves = Some(initial);
    let mut tiles = [Tile::default(), Tile::default()];
    let started = Instant::now();
    while playing(
        &games,
        &mut tiles,
        halves,
        started.elapsed(),
        |index, text| {
            warn(&format!("Game {}. {text}", index + 1));
        },
    )? {
        std::thread::sleep(Duration::from_millis(500));
        let next = targets(pair, output);
        if halves.is_some() && next.is_none() {
            warn("The shared display is unavailable. Waiting for it to return.");
        }
        halves = next;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
