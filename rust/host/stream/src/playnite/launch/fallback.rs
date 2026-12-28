//! Command-line launch and optional confirmation from Playnite's library connection.

use super::{LaunchState, Phase, START_TIMEOUT};
use crate::playnite::{CONNECTION, library_hello};
use butterpollo_session::playnite;
use butterpollo_win_io::playnite::Pipe;
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

pub(super) fn launch(
    program: &Path,
    id: &str,
    environment: &BTreeMap<String, String>,
    state: &Mutex<LaunchState>,
) -> bool {
    let game_args = ["--start", id];
    match butterpollo_win_io::playnite::launch(
        program,
        if id.is_empty() {
            &["--startfullscreen"]
        } else {
            &game_args
        },
        environment,
    ) {
        Ok(()) => {
            tracing::warn!(
                id,
                "Playnite CLI fallback requested; Quit game needs a confirmed game executable"
            );
            state.lock().unwrap().phase = Phase::Untracked;
            true
        }
        Err(error) => {
            tracing::error!(id, error = %format!("{error:#}"), "Playnite fallback launch failed");
            state.lock().unwrap().phase = Phase::Exited;
            false
        }
    }
}
/// A library connection can replay running games and report new starts. Never
/// send another launch or the stream environment. Let a manual sync replace
/// this listener, and release it as soon as the process watch can take over.
pub(super) fn confirm(id: &str, state: &Mutex<LaunchState>, stop: &AtomicBool) -> bool {
    let deadline = Instant::now() + START_TIMEOUT;
    while !stop.load(Ordering::Acquire) && Instant::now() < deadline {
        // Do not interrupt a snapshot or cover change, or wait on its lock during Quit.
        let pipe = CONNECTION
            .try_lock()
            .ok()
            .and_then(|_guard| Pipe::connect_cancellable(&library_hello(), stop).ok());
        if let Some(pipe) = pipe
            && listen(id, state, stop, deadline, &pipe.lines)
        {
            return true;
        }
        for _ in 0..10 {
            if stop.load(Ordering::Acquire) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    if !stop.load(Ordering::Acquire) {
        tracing::warn!(
            id,
            "Playnite did not confirm the game executable. Quit game cannot close this game"
        );
    }
    false
}

fn listen(
    id: &str,
    state: &Mutex<LaunchState>,
    stop: &AtomicBool,
    deadline: Instant,
    lines: &mpsc::Receiver<String>,
) -> bool {
    while !stop.load(Ordering::Acquire) && Instant::now() < deadline {
        let line = match lines.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => line,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => return false,
        };
        let message = playnite::parse(&line);
        if state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .library_start(id, message)
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn library_replay_tracks_only_the_selected_executable() {
        let (send, lines) = mpsc::channel();
        let state = Mutex::new(LaunchState {
            phase: Phase::Untracked,
            ..Default::default()
        });
        let stop = AtomicBool::new(false);
        let deadline = Instant::now() + START_TIMEOUT;
        let exe = std::env::current_dir().unwrap().join("Selected game.exe");
        let status = |name, id, program: &Path| {
            json!({"type":"status","status":{
                "name":name, "id":id, "exe":program, "installDir":exe.parent()
            }})
            .to_string()
        };
        send.send(json!({"type":"games","payload":[{"id":"abc","exe":exe}]}).to_string())
            .unwrap();
        send.send(status("gameStarted", "other", &exe)).unwrap();
        send.send(status("gameStopped", "abc", &exe)).unwrap();
        send.send(status("gameStarted", "abc", Path::new("relative.exe")))
            .unwrap();
        send.send(status("gameStarted", "abc", Path::new("")))
            .unwrap();
        drop(send);
        assert!(!listen("abc", &state, &stop, deadline, &lines));
        assert_eq!(state.lock().unwrap().phase, Phase::Untracked);
        assert!(!state.lock().unwrap().has_process_hint());

        let (send, lines) = mpsc::channel();
        send.send(status("gameStarted", "{ABC}", &exe)).unwrap();
        drop(send);
        assert!(listen("abc", &state, &stop, deadline, &lines));
        let guard = state.lock().unwrap();
        assert!(guard.verifying());
        assert_eq!(guard.process_folder(), "");
        assert_eq!(Path::new(&guard.exe), exe);
    }
}
