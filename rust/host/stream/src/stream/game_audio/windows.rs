//! WASAPI routes each program separately. Remember applications that have
//! yet to open sound, and check where existing streams play.
use super::Identity;
use butterpollo_win_io::audio_app_route::OnThePc;
#[cfg(windows)]
use {
    super::super::instance_audio::{self, Waiting},
    super::{Config, Session, Shared, routable},
    butterpollo_win_io::audio_app_route::{AppRoute, no_sound_yet},
    std::collections::BTreeMap,
};
#[cfg(windows)]
/// Every process of the captured tree plays on a virtual sink nobody hears,
/// so the game's sound reaches only the client (#59): a launcher's game
/// child too. When that fails, or the game keeps playing on the PC's
/// device, the stream says so.
#[derive(Default)]
pub(super) struct Routes {
    /// None: routing this process failed (said once, not retried).
    routed: BTreeMap<Identity, Option<AppRoute>>,
    /// Windows programs in the tree, never routed ([`super::windows_program`]).
    windows: std::collections::BTreeSet<Identity>,
    /// Processes that haven't opened their sound, tried again later.
    waiting: Waiting,
    failed: Option<String>,
    ticks: u32,
}
/// Where the game's sound reaches the PC.
#[derive(Debug, PartialEq)]
enum Elsewhere {
    /// A routed process opened it before its route; or, with `voice`, on
    /// the communications device the PC also plays on, it may be the
    /// game's voice chat.
    Opened { voice: bool },
    /// A Windows program in the game's tree, never routed, plays it.
    Windows(u32),
}
/// Of the game's processes `found` on the PC's device, the one to tell:
/// a routed one first, as the next start fixes it.
fn place(found: &OnThePc, windows: &std::collections::BTreeSet<Identity>) -> Option<Elsewhere> {
    let windows_program = |pid: &u32| windows.iter().any(|id| id.pid == *pid);
    if found.pids.iter().any(|pid| !windows_program(pid)) {
        return Some(Elsewhere::Opened {
            voice: found.maybe_voice,
        });
    }
    found.pids.first().map(|&pid| Elsewhere::Windows(pid))
}
#[cfg(windows)]
const OPENED_EARLY: &str = "Game sound also plays on the PC: the game opened its sound before Rubylight moved it to the virtual playback device. Windows keeps that choice, so it moves when the game starts again, unless the game picks its own output device in its settings: set it to the default device there.";
/// The PC's communications device is also where it plays the game: a
/// session there may be the game's voice chat, which stays on it, so the
/// warning names both.
#[cfg(windows)]
const OPENED_EARLY_OR_VOICE: &str = "Sound of the game plays on the PC, on its communications device: either the game's voice chat, which stays there, or game sound the game opened before Rubylight moved it to the virtual playback device, which moves when the game starts again.";
/// A process of the game has gone [`instance_audio::SILENT_FOR`] without
/// sound Rubylight sees, and nothing of the game is moved.
#[cfg(windows)]
const UNSEEN: &str = "Game sound may also play on the PC: Rubylight sees no sound of the game yet, so it can't move it to the virtual playback device. It does once the game plays sound.";
/// Seconds between the checks of where the game's sound plays.
#[cfg(windows)]
const PLACE_CHECK: u32 = 5;
#[cfg(windows)]
impl Routes {
    pub(super) fn update(&mut self, h: &Shared, s: &Session, config: &Config, tree: &[Identity]) {
        // New processes are routed before gone ones let go: they are often
        // the same program, which must not flip back to the PC in between.
        let now = std::time::Instant::now();
        self.waiting.retain(|identity| tree.contains(identity));
        for identity in tree {
            if self.routed.contains_key(identity)
                || self.windows.contains(identity)
                || !self.waiting.due(identity, now)
            {
                continue;
            }
            if !routable(identity.pid) {
                self.windows.insert(*identity);
                continue;
            }
            let route = match AppRoute::acquire(config, &h.directory, identity.pid) {
                // Windows takes its device once it opened its sound (#59):
                // tried again at a later look.
                Err(error) if no_sound_yet(&error) => {
                    if self.waiting.wait(*identity, now) {
                        tracing::warn!(
                            pid = identity.pid,
                            "the game's process has opened no sound Rubylight can see for {} s: Windows takes its device only once it does",
                            instance_audio::SILENT_FOR.as_secs()
                        );
                    }
                    continue;
                }
                route => route.map_err(|error| format!("{error:#}")),
            };
            self.waiting.done(identity);
            match route {
                Ok(route) => {
                    if let Some(device) = route.users_device() {
                        s.launch.warnings.set("audio_game_device", format!("The game plays on the device chosen for it in Windows' Volume mixer ({device}), not only on the client."));
                    }
                    self.routed.insert(*identity, Some(route));
                }
                Err(error) => {
                    tracing::warn!(
                        pid = identity.pid,
                        error,
                        "game audio stays on the PC's playback device"
                    );
                    self.failed = Some(error);
                    self.routed.insert(*identity, None);
                }
            }
        }
        self.routed.retain(|identity, _| tree.contains(identity));
        self.windows.retain(|identity| tree.contains(identity));
        if self.routed.values().all(Option::is_some) {
            self.failed = None;
        }
        if !self
            .routed
            .values()
            .flatten()
            .any(|route| route.users_device().is_some())
        {
            s.launch.warnings.clear("audio_game_device");
        }
        self.ticks += 1;
        let check = self.ticks.is_multiple_of(PLACE_CHECK);
        let elsewhere = if check {
            let live: Vec<&AppRoute> = self.routed.values().flatten().collect();
            let unrouted: Vec<u32> = self.windows.iter().map(|id| id.pid).collect();
            let found = AppRoute::plays_elsewhere(&live, &unrouted).unwrap_or_else(|error| {
                tracing::debug!(
                    error = format!("{error:#}"),
                    "where the game's sound plays can't be read"
                );
                OnThePc::default()
            });
            place(&found, &self.windows)
        } else {
            None
        };
        // Nothing of the game routed while a process waits long for its
        // sound: maybe the host can't see the game's sound at all.
        let unseen = self.waiting.said() && self.routed.values().flatten().next().is_none();
        match (&self.failed, elsewhere) {
            (Some(error), _) => s.launch.warnings.set("audio_game_host", format!("Game sound also plays on the PC: Rubylight could not move the game to a virtual playback device ({error}).")),
            (None, _) if unseen => s.launch.warnings.set("audio_game_host", UNSEEN),
            (None, Some(Elsewhere::Opened { voice: false })) => s.launch.warnings.set("audio_game_host", OPENED_EARLY),
            (None, Some(Elsewhere::Opened { voice: true })) => s.launch.warnings.set("audio_game_host", OPENED_EARLY_OR_VOICE),
            (None, Some(Elsewhere::Windows(pid))) => {
                let program = butterpollo_win_io::process::image_path(pid)
                    .and_then(|path| path.rsplit('\\').next().map(str::to_string))
                    .unwrap_or_else(|| format!("process {pid}"));
                s.launch.warnings.set("audio_game_host", format!("Game sound also plays on the PC: the game plays it through {program}, a Windows program Rubylight doesn't move, as that would move every program of it."));
            }
            (None, None) if check => s.launch.warnings.clear("audio_game_host"),
            (None, None) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A routed process still on the PC's device is the game's own sound
    /// opened before its route; a Windows program the game plays through is
    /// named, since it is never routed.
    #[test]
    fn sound_on_the_pc_is_told_by_who_plays_it() {
        let windows = std::collections::BTreeSet::from([Identity {
            pid: 30,
            started: 1,
        }]);
        let found = |pids: &[u32], maybe_voice| OnThePc {
            pids: pids.to_vec(),
            maybe_voice,
        };
        let opened = Some(Elsewhere::Opened { voice: false });
        assert_eq!(place(&found(&[], false), &windows), None);
        assert_eq!(place(&found(&[7], false), &windows), opened);
        assert_eq!(place(&found(&[7, 30], false), &windows), opened);
        assert_eq!(
            place(&found(&[7], true), &windows),
            Some(Elsewhere::Opened { voice: true }),
            "on a communications device that is also the PC's default it may be voice chat"
        );
        assert_eq!(
            place(&found(&[30], false), &windows),
            Some(Elsewhere::Windows(30))
        );
    }
}
