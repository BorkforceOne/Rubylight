//! The note on disk beside the encoder's rehearsal
//! ([`butterpollo_media_policy::rehearsal`]): written before the driver is asked, and put right
//! when the rehearsal ends or the host stops in the middle of it.

use butterpollo_media_policy::rehearsal::{Ended, Unfinished};
use std::{
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::Instant,
};

struct Running {
    path: PathBuf,
    key: String,
    /// Rehearsals that did not end before this one.
    before: Unfinished,
    began: Instant,
}

/// The rehearsal running now, if any.
#[derive(Default)]
pub struct RehearsalNote(Mutex<Option<Running>>);

impl RehearsalNote {
    fn running(&self) -> MutexGuard<'_, Option<Running>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a rehearsal with `key` as unfinished before it begins. `false` when there have been
    /// too many of those already: then there is none. An error means that nothing was counted, and
    /// a rehearsal nobody counts must not begin.
    fn begin(&self, path: &Path, key: &str) -> anyhow::Result<bool> {
        let mut running = self.running();
        let found = match std::fs::read(path) {
            Ok(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            // There is one, whatever it says.
            Err(_) => Some(String::new()),
        };
        let before = Unfinished::read(found.as_deref(), key);
        let allowed = before.allows_another();
        let note = if allowed { before.and_one() } else { before }.note(key);
        // Flushed to the disk before the driver is asked, or a blue screen would take it along.
        if found.as_deref() != Some(note.as_str()) {
            butterpollo_session::state::atomic_write(path, note.as_bytes())?;
        }
        if allowed {
            *running = Some(Running {
                path: path.to_owned(),
                key: key.to_owned(),
                before,
                began: Instant::now(),
            });
        }
        Ok(allowed)
    }

    /// Runs `rehearse`, and after a good one `check`, which asks the same driver for more. The
    /// note stands until both are back, so that a host that dies in either counts. `false` when
    /// neither ran ([`Self::begin`]).
    pub(super) fn run(
        &self,
        path: &Path,
        key: &str,
        rehearse: impl FnOnce() -> Ended,
        check: impl FnOnce() -> Ended,
    ) -> anyhow::Result<bool> {
        if !self.begin(path, key)? {
            return Ok(false);
        }
        let mut ended = rehearse();
        if ended == Ended::Encoded {
            ended = check();
        }
        self.end(ended);
        Ok(true)
    }

    /// The rehearsal came back. Does nothing once the host stops ([`Self::host_stops`]).
    fn end(&self, ended: Ended) {
        self.settle(|running| running.before.after(ended));
    }

    /// The host stops in good order. A rehearsal still in the driver, which cannot be interrupted,
    /// ends with the process and is no fault of the driver's.
    pub fn host_stops(&self) {
        self.settle(|running| running.before.after_stop(running.began.elapsed()));
    }

    fn settle(&self, unfinished: impl FnOnce(&Running) -> Unfinished) {
        let mut slot = self.running();
        let Some(running) = slot.take() else {
            return;
        };
        let unfinished = unfinished(&running);
        let result = if unfinished.is_none() {
            std::fs::remove_file(&running.path).map_err(Into::into)
        } else {
            let note = unfinished.note(&running.key);
            butterpollo_session::state::atomic_write(&running.path, note.as_bytes())
        };
        if let Err(error) = result {
            tracing::debug!(error = %format!("{error:#}"), "the encoder rehearsal's note stays: it counts as unfinished");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "8.0.3 GPU 1.2";

    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }

    fn file() -> (Folder, PathBuf) {
        let folder =
            std::env::temp_dir().join(format!("rubylight-rehearsal-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("encoder-rehearsal.txt");
        (Folder(folder), path)
    }

    /// A start of the host that is killed in the middle of the rehearsal.
    fn killed(path: &Path) -> bool {
        RehearsalNote::default().begin(path, KEY).unwrap()
    }

    #[test]
    fn a_host_stopped_in_the_middle_of_a_rehearsal_leaves_no_count() {
        let (_folder, path) = file();
        for _ in 0..5 {
            let note = RehearsalNote::default();
            assert!(note.begin(&path, KEY).unwrap());
            assert!(path.exists(), "counted before the driver is asked");
            note.host_stops();
            // The driver came back after all, while the host was on its way out.
            note.end(Ended::Stopped);
            assert!(!path.exists());
        }
    }

    #[test]
    fn two_starts_killed_in_the_rehearsal_turn_it_off_and_one_does_not() {
        let (_folder, path) = file();
        assert!(killed(&path));
        assert!(killed(&path));
        assert!(!killed(&path));
        assert!(!killed(&path));
        // Until the driver or the host is another one.
        assert!(RehearsalNote::default().begin(&path, "other").unwrap());
    }

    #[test]
    fn a_host_that_dies_twice_in_the_check_after_the_rehearsal_starts_without_both() {
        let (_folder, path) = file();
        let encoded = || Ended::Encoded;
        for _ in 0..2 {
            // The end of the host: nothing after it runs.
            let died = std::panic::catch_unwind(|| {
                RehearsalNote::default().run(&path, KEY, encoded, || panic!("the driver"))
            });
            assert!(died.is_err() && path.exists());
        }
        let never = || -> Ended { unreachable!("the driver is asked again") };
        let ran = RehearsalNote::default().run(&path, KEY, never, never);
        assert!(!ran.unwrap());
    }

    #[test]
    fn a_check_follows_only_a_good_rehearsal_and_a_lost_gpu_in_it_counts() {
        let (_folder, path) = file();
        let note = RehearsalNote::default();
        let never = || -> Ended { unreachable!() };
        assert!(note.run(&path, KEY, || Ended::Refused, never).unwrap());
        assert!(
            note.run(&path, KEY, || Ended::Encoded, || Ended::Encoded)
                .unwrap()
        );
        assert!(!path.exists());
        assert!(
            note.run(&path, KEY, || Ended::Encoded, || Ended::DeviceLost)
                .unwrap()
        );
        assert!(!note.run(&path, KEY, never, never).unwrap());
    }

    #[test]
    fn a_rehearsal_that_ends_well_starts_the_row_again_but_not_the_sum() {
        let (_folder, path) = file();
        let ends_well = || {
            let note = RehearsalNote::default();
            let began = note.begin(&path, KEY).unwrap();
            note.end(Ended::Encoded);
            began
        };
        assert!(ends_well());
        assert!(!path.exists());
        for _ in 0..4 {
            assert!(killed(&path));
            ends_well();
        }
        assert!(!killed(&path));
    }

    #[test]
    fn an_ordinary_stop_neither_forgets_nor_counts() {
        let (_folder, path) = file();
        let note = RehearsalNote::default();
        assert!(killed(&path));
        assert!(note.begin(&path, KEY).unwrap());
        note.host_stops();
        assert!(killed(&path));
        assert!(!killed(&path));
    }

    #[test]
    fn a_driver_seen_to_fail_is_not_asked_again() {
        let (_folder, path) = file();
        let note = RehearsalNote::default();
        assert!(note.begin(&path, KEY).unwrap());
        note.end(Ended::DeviceLost);
        assert!(!killed(&path));
    }

    #[test]
    fn a_rehearsal_that_cannot_be_counted_does_not_begin() {
        let (folder, _) = file();
        // A folder in the note's place can be neither read nor replaced.
        let path = folder.0.join("taken");
        std::fs::create_dir_all(path.join("inside")).unwrap();
        let note = RehearsalNote::default();
        assert!(!note.begin(&path, KEY).unwrap_or(false));
        assert!(note.running().is_none());
    }
}
