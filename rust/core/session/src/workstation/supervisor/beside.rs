//! What a background game's worker asks Windows about on a second thread.
//!
//! One thread of the worker fetches the game's pictures and sound. Its questions about the
//! session's speakers, controllers and displays take Windows 15 to 45 ms together. Asked there,
//! the picture before them came late and the one after them was lost. So another thread asks
//! them every [`RENEWED`], for as long as there is picture after picture.
//!
//! The pictures' thread only looks whether the last good answer still counts: for [`STANDS`]
//! from the moment it was asked for. If it is older, that thread asks Windows itself, as it does
//! without this one. An answer that finds something changed ends it for everybody and for good.
//! What Windows reports by itself never waits for either.

use super::standing::{RENEWED, STANDS};
use std::{
    sync::{Mutex, MutexGuard, Weak},
    time::{Duration, Instant},
};

/// Slow answers leave Windows a moment between two rounds.
const REST: Duration = Duration::from_millis(10);

/// Something had changed.
#[derive(Debug, PartialEq, Eq)]
pub struct Lost;

#[derive(Default)]
struct Seen {
    first: Option<Instant>,
    last: Option<Instant>,
    /// Somebody looked in the round that runs now, and in the one before.
    looked: bool,
    looked_before: bool,
    lost: bool,
}

#[derive(Default)]
pub struct Beside(Mutex<Seen>);

impl Beside {
    /// Whether the other thread's last answer counts, so that nobody has to ask again now. `own`
    /// is when the caller itself last asked and found everything in place. The other thread can
    /// only compare with what it saw at its start, so one own answer after that comes first.
    pub fn stands(&self, own: Option<Instant>, now: Instant) -> Result<bool, Lost> {
        let mut seen = self.seen()?;
        seen.looked = true;
        let counts = seen
            .last
            .and_then(|at| now.checked_duration_since(at))
            .is_some_and(|age| age < STANDS);
        Ok(counts && own >= seen.first)
    }

    /// The other thread's work, until nobody holds `beside` any more or `ask` finds a change. It
    /// begins once that thread is ready to compare.
    pub fn keep(beside: &Weak<Self>, mut ask: impl FnMut() -> bool) -> Result<(), Lost> {
        let mut due = Instant::now();
        while let Some(beside) = beside.upgrade() {
            beside.round(&Instant::now, &mut ask)?;
            drop(beside);
            due += RENEWED;
            let now = Instant::now();
            std::thread::sleep(due.saturating_duration_since(now).max(REST));
            due = due.max(now);
        }
        Ok(())
    }

    /// Nobody looks at a paused game's pictures, and then Windows isn't asked here either.
    fn round(&self, now: &impl Fn() -> Instant, ask: impl FnOnce() -> bool) -> Result<(), Lost> {
        let mut seen = self.seen()?;
        let looked = std::mem::take(&mut seen.looked);
        let wanted = std::mem::replace(&mut seen.looked_before, looked) && looked;
        drop(seen);
        if !wanted {
            return Ok(());
        }
        let asked = now();
        let good = ask();
        let mut seen = self.seen()?;
        if !good {
            seen.lost = true;
            return Err(Lost);
        }
        seen.first.get_or_insert(asked);
        seen.last = Some(asked);
        Ok(())
    }

    fn seen(&self) -> Result<MutexGuard<'_, Seen>, Lost> {
        self.0.lock().ok().filter(|seen| !seen.lost).ok_or(Lost)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const MS: Duration = Duration::from_millis(1);

    /// Two looks, each before a round, as with picture after picture.
    fn streaming(beside: &Beside, at: Instant) {
        for _ in 0..2 {
            assert_eq!(beside.stands(None, at), Ok(false));
            let _ = beside.round(&|| at, || true);
        }
    }

    #[test]
    fn an_answer_counts_for_a_tenth_of_a_second_from_its_question() {
        let (beside, start) = (Beside::default(), Instant::now());
        assert_eq!(beside.stands(Some(start), start), Ok(false), "no answer");
        streaming(&beside, start);
        for (after, counts) in [(0, true), (99, true), (100, false), (5000, false)] {
            assert_eq!(beside.stands(Some(start), start + after * MS), Ok(counts));
        }
        // However long Windows took: the age is that of the question.
        let asked = start + 200 * MS;
        beside.stands(None, asked).unwrap();
        let clock = std::cell::Cell::new(asked);
        let slow = || {
            clock.set(asked + 45 * MS);
            true
        };
        beside.round(&|| clock.get(), slow).unwrap();
        assert_eq!(beside.stands(Some(asked), asked + 99 * MS), Ok(true));
        assert_eq!(beside.stands(Some(asked), asked + 100 * MS), Ok(false));
    }

    #[test]
    fn the_pictures_thread_asks_once_itself_after_the_other_one_began() {
        let (beside, start) = (Beside::default(), Instant::now());
        streaming(&beside, start);
        assert_eq!(beside.stands(None, start), Ok(false));
        // What changed between that question and the other thread's start, neither would see.
        assert_eq!(beside.stands(Some(start - MS), start), Ok(false));
        assert_eq!(beside.stands(Some(start), start + MS), Ok(true));
        // The later answers need no further one.
        let later = start + 60 * MS;
        beside.round(&|| later, || true).unwrap();
        assert_eq!(beside.stands(Some(start), later + 99 * MS), Ok(true));
    }

    #[test]
    fn a_change_ends_it_for_good() {
        let (beside, start) = (Beside::default(), Instant::now());
        streaming(&beside, start);
        assert_eq!(beside.stands(Some(start), start), Ok(true));
        assert_eq!(beside.round(&|| start, || false), Err(Lost));
        assert_eq!(beside.stands(Some(start), start), Err(Lost));
        assert_eq!(beside.round(&|| start, || true), Err(Lost));
    }

    #[test]
    fn a_look_now_and_then_asks_nothing_here() {
        let (beside, start) = (Beside::default(), Instant::now());
        let unasked = || panic!("nobody streams");
        beside.round(&|| start, unasked).unwrap();
        // A paused game's worker looks every other round.
        for _ in 0..3 {
            assert_eq!(beside.stands(Some(start), start), Ok(false));
            beside.round(&|| start, unasked).unwrap();
            beside.round(&|| start, unasked).unwrap();
        }
    }

    #[test]
    fn the_thread_ends_with_its_worker_and_with_a_change() {
        let beside = Arc::new(Beside::default());
        let weak = Arc::downgrade(&beside);
        let thread = std::thread::spawn(move || Beside::keep(&weak, || true));
        let start = Instant::now();
        while !beside.stands(Some(Instant::now()), Instant::now()).unwrap() {
            assert!(start.elapsed() < Duration::from_secs(10), "no answer");
            std::thread::sleep(MS);
        }
        drop(beside);
        assert_eq!(thread.join().unwrap(), Ok(()));

        let beside = Arc::new(Beside::default());
        let weak = Arc::downgrade(&beside);
        let thread = std::thread::spawn(move || Beside::keep(&weak, || false));
        while beside.stands(None, Instant::now()).is_ok() {
            assert!(start.elapsed() < Duration::from_secs(10), "no end");
            std::thread::sleep(MS);
        }
        assert_eq!(thread.join().unwrap(), Err(Lost));
    }
}
