//! Whether the virtual speakers stay after a disconnect from Desktop.
//!
//! A game left running keeps them (`hold_sink_while_paused`, nightjar#7) until it ends. Desktop
//! never ends, so kept for it they would leave the PC silent. They stay only for a program that
//! really played while the last device left, so a game started by hand has its sound on reconnect
//! (#226), and only until that program closed its sound.

use anyhow::Result;
use butterpollo_win_io::audio_app_route::Player;
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

/// Listen at least this long, whatever the revert delay: a game can be silent for a moment.
const LISTEN: Duration = Duration::from_secs(1);
const LOOK_EVERY: Duration = Duration::from_millis(250);
/// How often to look whether the program that played still has its sound open: that can take hours.
const HOLD_LOOK_EVERY: Duration = Duration::from_secs(2);
/// A program that opens its sound anew, for another device or a level, has it back by then.
const CLOSED_FOR: Duration = Duration::from_secs(10);

/// What played on the virtual speakers since the last stream left them.
#[derive(Default)]
pub(crate) struct DesktopSound {
    heard: BTreeSet<u32>,
    next_look: Option<Instant>,
    /// Since when none of the programs heard has its sound open there.
    closed_since: Option<Instant>,
    told: bool,
}

impl DesktopSound {
    /// Whether the speakers stay, `idle` after the last stream left them. `delay` is how long
    /// they stay in any case (`dd_config_revert_delay`).
    pub(super) fn holds(
        &mut self,
        now: Instant,
        idle: Duration,
        delay: Duration,
        players: impl FnOnce() -> Result<Vec<Player>>,
    ) -> bool {
        let listening = idle < delay.max(LISTEN);
        if self.next_look.is_none_or(|at| now >= at) {
            self.next_look = Some(
                now + if listening {
                    LOOK_EVERY
                } else {
                    HOLD_LOOK_EVERY
                },
            );
            // Nothing is known to play on a device that cannot be read, such as one that is gone.
            let players = players().unwrap_or_else(|error| {
                tracing::debug!(error = %format!("{error:#}"), "could not read what plays on the virtual speakers");
                vec![]
            });
            if listening {
                self.heard
                    .extend(players.iter().filter(|p| p.sounding).map(|p| p.pid));
            }
            if players.iter().any(|p| self.heard.contains(&p.pid)) {
                self.closed_since = None;
            } else {
                self.closed_since.get_or_insert(now);
            }
        }
        if listening {
            return true;
        }
        let holds = !self.heard.is_empty()
            && self
                .closed_since
                .is_none_or(|since| now.saturating_duration_since(since) < CLOSED_FOR);
        if !holds {
            tracing::info!(
                "nothing plays after the disconnect from Desktop; the PC gets its own speakers back"
            );
        } else if !std::mem::replace(&mut self.told, true) {
            tracing::info!(
                pids = ?self.heard,
                "a program still plays after the disconnect from Desktop; keeping the virtual speakers for it"
            );
        }
        holds
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::test_support::Fixture;
    use butterpollo_config::config::Config;
    use butterpollo_win_io::audio_route::Route;
    use std::sync::Arc;

    /// A host whose device was on Desktop and left at `start`.
    struct Left {
        fixture: Fixture,
        start: Instant,
    }
    impl Left {
        fn desktop(settings: &str) -> Self {
            let fixture = Fixture::new();
            let host = &fixture.host;
            *host.config.write().unwrap() = Config::parse(settings).unwrap();
            let desktop = crate::process::RunningApp::with_environment(
                &butterpollo_session::state::App::desktop(),
                Default::default(),
            )
            .unwrap();
            assert!(desktop.is_desktop());
            *host.current_app.lock().unwrap() = Some(desktop);
            *host.app_audio.lock().unwrap() = Some(Arc::new(Route::detached(&host.directory)));
            Self {
                fixture,
                start: Instant::now(),
            }
        }
        /// Whether the virtual speakers are still there `ms` after the device left, with
        /// `players` on them now: (pid, sounding).
        fn held(&self, ms: u64, players: &[(u32, bool)]) -> bool {
            let players = players
                .iter()
                .map(|&(pid, sounding)| Player { pid, sounding })
                .collect();
            self.fixture
                .host
                .reap_idle_audio_at(self.start + Duration::from_millis(ms), |_| Ok(players));
            self.fixture.host.app_audio.lock().unwrap().is_some()
        }
    }

    #[test]
    fn a_disconnect_from_desktop_gives_the_pc_its_speakers_back() {
        // A chat program has its sound open but plays none.
        let left = Left::desktop("");
        for ms in [0, 1000, 2000, 2900] {
            assert!(left.held(ms, &[(7, false)]), "{ms}");
        }
        assert!(!left.held(3000, &[(7, false)]));

        // Without a revert delay it still listens for a second.
        let left = Left::desktop("dd_config_revert_delay=0");
        assert!(left.held(0, &[]));
        assert!(left.held(900, &[]));
        assert!(!left.held(1000, &[]));

        // Speakers that cannot be read are not kept.
        let left = Left::desktop("");
        for ms in [0, 3000] {
            left.fixture
                .host
                .reap_idle_audio_at(left.start + Duration::from_millis(ms), |_| {
                    anyhow::bail!("the device is gone")
                });
        }
        assert!(left.fixture.host.app_audio.lock().unwrap().is_none());
    }

    #[test]
    fn a_game_started_by_hand_from_desktop_keeps_its_sound_for_the_reconnect() {
        let left = Left::desktop("");
        assert!(left.held(0, &[(7, false), (9, false)]));
        assert!(left.held(1000, &[(7, false), (9, true)]));
        // Silent from here on, as a paused game is; and closed for a moment, as at a level load.
        assert!(left.held(3000, &[(7, false), (9, false)]));
        assert!(left.held(3_600_000, &[(9, false)]));
        assert!(left.held(3_602_000, &[]));
        assert!(left.held(3_605_000, &[(9, false)]));
        // Another program that starts to play now does not count for it.
        assert!(left.held(4_000_000, &[(7, true)]));
        assert!(left.held(4_009_000, &[(7, true)]));
        assert!(!left.held(4_010_000, &[(7, true)]));
    }

    /// Housekeeping asks ten times a second, and each look at the programs asks Windows.
    #[test]
    fn a_program_that_plays_for_hours_is_looked_at_only_now_and_then() {
        let (mut sound, start) = (DesktopSound::default(), Instant::now());
        let looks = std::cell::Cell::new(0);
        let mut looks_until = |from: u64, to: u64| {
            looks.set(0);
            for ms in (from..to).step_by(100) {
                let idle = Duration::from_millis(ms);
                assert!(sound.holds(start + idle, idle, Duration::from_secs(3), || {
                    looks.set(looks.get() + 1);
                    Ok(vec![Player {
                        pid: 9,
                        sounding: true,
                    }])
                }));
            }
            looks.get()
        };
        assert_eq!(looks_until(0, 3000), 10);
        assert_eq!(looks_until(3000, 63_000), 30);
    }

    #[test]
    fn a_reconnect_listens_again_at_the_next_disconnect() {
        let left = Left::desktop("");
        assert!(left.held(0, &[(9, true)]));
        assert!(left.held(4000, &[(9, false)]));
        let stream = left.fixture.host.app_audio.lock().unwrap().clone();
        assert!(left.held(5000, &[(9, false)]));
        drop(stream);
        // The game is silent throughout this time.
        assert!(left.held(6000, &[(9, false)]));
        assert!(left.held(8900, &[(9, false)]));
        assert!(!left.held(9000, &[(9, false)]));
    }
}
