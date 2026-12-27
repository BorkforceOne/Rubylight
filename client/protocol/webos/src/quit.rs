//! Close the game from the Control Center or PC list. Both paths wait off the UI thread
//! and report the outcome through the same Quit event.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use nightjar_core::http::native_api::session::GameTarget;
use nightjar_core::http::{Error, HostClient, InfoPath};
use nightjar_desktop_config::strings::tr;

use crate::logf;
use crate::power::describe;

const RETRY_DELAY: Duration = Duration::from_millis(500);
const QUIT_TIMEOUT: Duration = Duration::from_secs(60);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

enum Progress {
    Verifying,
    Done(Result<(), String>),
}

/// The PC did not say whether the game is closed.
fn no_answer() -> String {
    tr("Check that the PC is on and on this network, then try again.").to_owned()
}

/// The PC answered, and the game still runs there.
fn declined() -> String {
    tr("The PC declined to quit the game.").to_owned()
}

/// A cancel request has no read timeout. Bound it here so a stalled PC cannot hold the
/// stop gate forever. A 599 starts a shorter, read-only wait within the same deadline.
pub fn quit_app(client: HostClient, target: Option<GameTarget>) -> Result<(), String> {
    let canceller = client.canceller();
    let deadline = Instant::now() + QUIT_TIMEOUT;
    let (tx, rx) = mpsc::channel();
    thread::Builder::new()
        .name("quit-game".into())
        .spawn(move || {
            let result = quit_game(
                target.as_ref(),
                |game| client.cancel_game(game),
                || {
                    // Tell the waiting thread to shorten the timeout even if serverinfo stalls.
                    tx.send(Progress::Verifying).map_err(|_| Error::Cancelled)?;
                    while !client.is_cancelled() {
                        match client.server_info_checked(true) {
                            Ok((info, InfoPath::Pinned)) if info.current_game == 0 => return Ok(()),
                            Ok((_, InfoPath::Pinned)) | Err(Error::Io(_)) => {
                                thread::sleep(RETRY_DELAY)
                            }
                            Ok(_) => return Err(Error::NotPaired),
                            Err(e) => return Err(e),
                        }
                    }
                    Err(Error::Cancelled)
                },
                RETRY_DELAY,
            );
            let _ = tx.send(Progress::Done(result));
        })
        .map_err(|e| {
            logf!("the quit request could not start: {e}");
            no_answer()
        })?;

    let mut verifying = false;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let timeout = if verifying {
            remaining.min(CLOSE_TIMEOUT)
        } else {
            remaining
        };
        match rx.recv_timeout(timeout) {
            Ok(Progress::Done(result)) => return result,
            Ok(Progress::Verifying) => verifying = true,
            Err(RecvTimeoutError::Timeout) => {
                canceller.cancel();
                return Err(if verifying { declined() } else { no_answer() });
            }
            Err(RecvTimeoutError::Disconnected) => return Err(no_answer()),
        }
    }
}

/// Only a legacy refusal can race RTSP teardown. A guarded acknowledgement
/// names the exact game, so a later serverinfo result cannot confirm it.
fn quit_game(
    target: Option<&GameTarget>,
    mut cancel: impl FnMut(Option<&GameTarget>) -> Result<bool, Error>,
    verify_closed: impl FnOnce() -> Result<(), Error>,
    retry_delay: Duration,
) -> Result<(), String> {
    let mut result = cancel(target);
    if target.is_none() && matches!(result, Ok(false)) {
        thread::sleep(retry_delay);
        result = cancel(None);
    }
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err(declined()),
        Err(e) if target.is_none() && e.http_status() == Some(599) => {
            verify_closed().map_err(|e| describe(&e))
        }
        Err(e) => Err(describe(&e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_targeted_quit_never_retries_or_rechecks_the_replacement() {
        check_refusal(GameTarget::parse("7.321cc676-7410-4bdf-bd40-ad077d399d19.3").unwrap());
        check_refusal(GameTarget::for_stream(
            7,
            "321cc676-7410-4bdf-bd40-ad077d399d19",
        ));
    }

    fn check_refusal(game: GameTarget) {
        for refusal in [None, Some(409), Some(599)] {
            let mut calls = 0;
            let result = quit_game(
                Some(&game),
                |sent| {
                    calls += 1;
                    assert_eq!(sent, Some(&game));
                    match refusal {
                        Some(code) => Err(Error::Status {
                            code,
                            message: String::new(),
                        }),
                        None => Ok(false),
                    }
                },
                || panic!("a new serverinfo cannot confirm an earlier game"),
                Duration::ZERO,
            );
            assert!(result.is_err());
            assert_eq!(calls, 1);
        }
    }

    #[test]
    fn retries_only_one_decline() {
        for accepted in [false, true] {
            let mut replies = [false, accepted].into_iter();
            let result = quit_game(
                None,
                |_| Ok(replies.next().unwrap()),
                || unreachable!(),
                Duration::ZERO,
            );
            assert_eq!(result.is_ok(), accepted);
            assert!(replies.next().is_none());
        }
    }

    #[test]
    fn still_running_only_checks_status_and_never_resends_cancel() {
        for closed in [false, true] {
            let mut calls = 0;
            let result = quit_game(
                None,
                |_| {
                    calls += 1;
                    Err(Error::Status {
                        code: 599,
                        message: String::new(),
                    })
                },
                || {
                    if closed {
                        Ok(())
                    } else {
                        Err(Error::NotPaired)
                    }
                },
                Duration::ZERO,
            );
            assert_eq!(calls, 1);
            assert_eq!(result.is_ok(), closed);
        }
    }

    #[test]
    fn ordinary_errors_are_reported_without_retry_or_poll() {
        let mut calls = 0;
        let result = quit_game(
            None,
            |_| {
                calls += 1;
                Err(Error::CertificateMismatch)
            },
            || unreachable!(),
            Duration::ZERO,
        );
        assert_eq!(calls, 1);
        assert_eq!(
            result.unwrap_err(),
            nightjar_desktop_config::failure_text::ANOTHER_PC_ANSWERS
        );
    }
}
