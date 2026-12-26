//! Wake this device's idle GPU probe after a quiet NVENC picture (#315).
//! The stall watch owns the query and always finishes an outstanding one before the next.
use super::{PROBE_EVERY, now};
use butterpollo_media_policy::after_picture::{Next, Pace, Queries};
use std::sync::{
    Arc, OnceLock, Weak,
    atomic::{AtomicU64, Ordering},
};
use std::thread;

#[derive(Default)]
pub(crate) struct Signals {
    pub(super) follows: OnceLock<thread::Thread>,
    submitted: AtomicU64,
    collected: AtomicU64,
}

/// The stream thread's side of the query after a picture. It stores a time
/// and wakes the probe's thread: no lock, no wait, and no wake at a game's pace.
#[derive(Default)]
pub(crate) struct Pictures {
    gpu: Option<Arc<Signals>>,
    pace: Pace,
    nvenc: bool,
}
impl Pictures {
    pub(super) fn new(gpu: Arc<Signals>) -> Self {
        Self {
            gpu: Some(gpu),
            ..Self::default()
        }
    }
    /// A picture goes into the encoder; `new` unless it repeats the last one.
    pub fn submitted(&mut self, new: bool, nvenc: bool) {
        self.submitted_at(now(), new, nvenc);
    }
    fn submitted_at(&mut self, now: u64, new: bool, nvenc: bool) {
        let Some(gpu) = self.gpu.as_ref().filter(|gpu| gpu.follows.get().is_some()) else {
            return;
        };
        // The probe can attach after the only change on a still desktop.
        // Start its observation window even when it first sees a repeat.
        if new || (nvenc && !self.nvenc) {
            self.pace.new_picture(now);
        }
        self.nvenc = nvenc;
        gpu.submitted.store(now, Ordering::Relaxed);
    }
    /// The encoder has given a picture back.
    pub fn collected(&self) {
        self.collected_at(now());
    }
    fn collected_at(&self, now: u64) {
        let Some(gpu) = &self.gpu else { return };
        let Some(thread) = gpu.follows.get() else {
            return;
        };
        if self.nvenc && self.pace.quiet(now) {
            gpu.collected.store(now, Ordering::Release);
            thread.unpark();
        }
    }
    /// For tests: a probe whose query thread is the caller's.
    #[cfg(test)]
    pub fn followed_by_this_thread() -> (Arc<Signals>, Self) {
        let probe = Arc::new(Signals::default());
        probe.follows.set(thread::current()).unwrap();
        (probe.clone(), Self::new(probe))
    }
}
impl Signals {
    /// Waits until the next query is due: true for one after a picture, `None`
    /// once the stream has ended.
    pub(super) fn wait(probe: &Weak<Self>, sent: u64, finished: u64) -> Option<bool> {
        loop {
            // Held for the look only: the stream can end during the wait.
            let queries = {
                let probe = probe.upgrade()?;
                Queries {
                    sent,
                    finished,
                    collected: probe.collected.load(Ordering::Acquire),
                    submitted: probe.submitted.load(Ordering::Relaxed),
                }
            };
            match queries.next(now(), PROBE_EVERY) {
                Next::Query { after_picture } => return Some(after_picture),
                Next::Park(wait) => thread::park_timeout(wait),
                Next::Sleep(wait) => thread::sleep(wait),
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn a_picture_of_a_quiet_screen_wakes_the_probe_and_a_game_s_never_does() {
        let ms = |ms: u64| ms * 1_000_000;
        let woken = |gap: u64, nvenc: bool| {
            let (probe, mut pictures) = Pictures::followed_by_this_thread();
            let mut woken = 0;
            for picture in 1..=60 {
                pictures.submitted_at(ms(picture * gap), true, nvenc);
                pictures.collected_at(ms(picture * gap + 5));
                assert_eq!(probe.submitted.load(Ordering::Relaxed), ms(picture * gap));
                woken +=
                    u32::from(probe.collected.load(Ordering::Relaxed) == ms(picture * gap + 5));
            }
            woken
        };
        // All but the first second of a desktop that changes nine times a second.
        assert_eq!(woken(109, true), 50);
        assert_eq!(woken(16, true), 0, "a game at 60 fps");
        assert_eq!(woken(33, true), 0, "a game at 30 fps");
        assert_eq!(woken(109, false), 0, "another encoder");
    }

    #[test]
    fn repeats_between_the_changes_are_no_game() {
        let ms = |ms: u64| ms * 1_000_000;
        let (probe, mut pictures) = Pictures::followed_by_this_thread();
        for picture in 0..200 {
            let at = ms(1 + picture * 16);
            pictures.submitted_at(at, picture % 7 == 0, true);
            pictures.collected_at(at + ms(5));
        }
        assert_eq!(
            probe.collected.load(Ordering::Relaxed),
            ms(1 + 199 * 16 + 5)
        );
    }

    #[test]
    fn a_late_probe_and_a_rebuilt_encoder_can_start_with_only_repeats() {
        let probe = Arc::new(Signals::default());
        let mut pictures = Pictures::new(probe.clone());
        pictures.submitted_at(1, true, true);
        probe.follows.set(thread::current()).unwrap();
        for start in [10, 2_000_000_010] {
            let previous = probe.collected.load(Ordering::Relaxed);
            pictures.submitted_at(start, false, true);
            pictures.collected_at(start + 1);
            assert_eq!(probe.collected.load(Ordering::Relaxed), previous);
            let later = start + 1_100_000_000;
            pictures.submitted_at(later, false, true);
            pictures.collected_at(later + 1);
            assert_eq!(probe.collected.load(Ordering::Relaxed), later + 1);
            pictures = Pictures::new(probe.clone());
        }
    }

    #[test]
    fn a_probe_that_does_not_follow_pictures_is_left_alone() {
        let probe = Arc::new(Signals::default());
        let mut pictures = Pictures::new(probe.clone());
        pictures.submitted(true, true);
        pictures.collected();
        assert_eq!(probe.submitted.load(Ordering::Relaxed), 0);
        assert_eq!(probe.collected.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn the_query_after_a_picture_does_not_wait_for_the_next_check() {
        let (probe, _pictures) = Pictures::followed_by_this_thread();
        let weak = Arc::downgrade(&probe);
        let begin = now();
        let waker = {
            let (probe, waiting) = (probe.clone(), thread::current());
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(20));
                probe.collected.store(now(), Ordering::Release);
                waiting.unpark();
            })
        };
        assert_eq!(Signals::wait(&weak, begin, begin), Some(true));
        let waited = Duration::from_nanos(now() - begin);
        assert!(waited < PROBE_EVERY, "{waited:?}");
        waker.join().unwrap();
        // The stream has ended: so does the wait.
        drop((probe, _pictures));
        assert_eq!(Signals::wait(&weak, now(), now()), None);
    }
}
