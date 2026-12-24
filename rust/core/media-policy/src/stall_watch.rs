//! Finds a thread that stopped making progress. The thread marks each phase
//! it enters; a watcher reports once when the newest mark is older than a
//! limit, and once more when the thread marks again, with how long it was
//! stuck and in which phase. Idle phases (waiting for work) never count.
//!
//! [`Silence`] does the same for the graphics card behind a stream: how long it has
//! answered nothing.
use std::time::Duration;

/// A card this long without an answer is not only busy: whatever its driver is asked now waits
/// inside it. A trivial query took 385 ms at most in 525 streams on an RX 7900 XT, apart from
/// those in which the card hung.
pub const CARD_SILENT: Duration = Duration::from_millis(500);
/// Nothing new is started on such a card.
pub const CARD_HUNG: Duration = Duration::from_secs(2);
/// No stream came back after a longer silence. Shorter ones do: Windows took 10 s to reset a hung
/// game, and the streams beside it went on.
pub const CARD_GIVE_UP: Duration = Duration::from_secs(15);
/// By then the card is asked once more, on a new device: the first question can stay in the driver
/// when the card has long come back. A card that is well has two seconds for what takes it 0.1.
pub const CARD_ASKED_ANEW: Duration = Duration::from_secs(13);

/// For how long a graphics card has answered nothing, looked at every few milliseconds.
#[derive(Debug, Default)]
pub struct Silence {
    since: u64,
    checked: u64,
    length: Duration,
}
impl Silence {
    /// Two looks further apart than this were not kept apart by the card: the PC slept, or the
    /// whole host stood. Only this much of such a gap counts.
    const LONGEST_LOOK: Duration = Duration::from_millis(250);

    /// `asked`: when the unanswered question was put, 0 when none is open. `picture`: when Windows
    /// composed the newest picture, which it cannot on a card that hangs, so it is an answer too.
    /// All on one clock, in nanoseconds.
    pub fn check(&mut self, asked: u64, picture: u64, now: u64) -> Duration {
        let since = if asked == 0 { 0 } else { asked.max(picture) };
        let from = if since == self.since {
            self.checked.max(since)
        } else {
            self.length = Duration::ZERO;
            since
        };
        self.since = since;
        self.checked = now;
        if since != 0 {
            self.length += Duration::from_nanos(now.saturating_sub(from)).min(Self::LONGEST_LOOK);
        }
        self.length
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Stalled { phase: u8, ms: u64 },
    Resumed { phase: u8, ms: u64 },
}

#[derive(Default)]
pub struct Watch {
    /// The mark the thread is stuck at, and its phase.
    stuck: Option<(u64, u8)>,
}
impl Watch {
    /// `at` (the newest mark) and `now` are nanoseconds on one clock.
    pub fn check(&mut self, at: u64, phase: u8, idle: bool, now: u64, limit: u64) -> Option<Event> {
        if let Some((since, stuck_phase)) = self.stuck {
            if at == since {
                return None;
            }
            self.stuck = None;
            return Some(Event::Resumed {
                phase: stuck_phase,
                ms: at.saturating_sub(since) / 1_000_000,
            });
        }
        if idle || now.saturating_sub(at) < limit {
            return None;
        }
        self.stuck = Some((at, phase));
        Some(Event::Stalled {
            phase,
            ms: now.saturating_sub(at) / 1_000_000,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const MS: u64 = 1_000_000;

    /// The silence after looks every 50 ms from `from` to `to`.
    fn look(silence: &mut Silence, asked: u64, picture: u64, from: u64, to: u64) -> Duration {
        (from..=to)
            .step_by(50)
            .map(|at| silence.check(asked * MS, picture * MS, at * MS))
            .last()
            .unwrap()
    }

    #[test]
    fn a_card_is_silent_from_an_unanswered_question_until_its_answer() {
        let mut silence = Silence::default();
        assert_eq!(look(&mut silence, 0, 0, 1_000, 5_000), Duration::ZERO);
        assert_eq!(
            look(&mut silence, 5_000, 0, 5_050, 20_000),
            Duration::from_secs(15)
        );
        assert_eq!(look(&mut silence, 0, 0, 20_050, 20_100), Duration::ZERO);
        // The next question starts from nothing.
        assert_eq!(
            look(&mut silence, 20_100, 0, 20_150, 20_600),
            Duration::from_millis(500)
        );
    }

    #[test]
    fn a_new_picture_is_an_answer() {
        let mut silence = Silence::default();
        assert_eq!(
            look(&mut silence, 1_000, 900, 1_050, 6_000),
            Duration::from_secs(5)
        );
        assert_eq!(
            look(&mut silence, 1_000, 5_990, 6_050, 6_100),
            Duration::from_millis(110)
        );
    }

    #[test]
    fn a_pc_that_slept_has_not_waited_for_its_card() {
        let mut silence = Silence::default();
        look(&mut silence, 1_000, 0, 1_050, 1_100);
        // An hour later the question from before the sleep is still open for a moment.
        let hour = 3_600_000;
        assert_eq!(
            silence.check(1_000 * MS, 0, (1_100 + hour) * MS),
            Duration::from_millis(350)
        );
        // The first look at an old question counts no more either.
        assert_eq!(
            Silence::default().check(1_000 * MS, 0, hour * MS),
            Duration::from_millis(250)
        );
    }

    #[test]
    fn a_stall_is_reported_once_and_its_length_when_the_thread_moves_on() {
        let mut watch = Watch::default();
        assert_eq!(watch.check(100 * MS, 4, false, 400 * MS, 500 * MS), None);
        assert_eq!(
            watch.check(100 * MS, 4, false, 650 * MS, 500 * MS),
            Some(Event::Stalled { phase: 4, ms: 550 })
        );
        assert_eq!(watch.check(100 * MS, 4, false, 4000 * MS, 500 * MS), None);
        // The next mark ends it: stuck from the last mark to this one.
        assert_eq!(
            watch.check(4580 * MS, 1, false, 4600 * MS, 500 * MS),
            Some(Event::Resumed { phase: 4, ms: 4480 })
        );
        assert_eq!(watch.check(4580 * MS, 1, false, 4700 * MS, 500 * MS), None);
        // And a later stall is reported again.
        assert_eq!(
            watch.check(4580 * MS, 2, false, 5100 * MS, 500 * MS),
            Some(Event::Stalled { phase: 2, ms: 520 })
        );
    }

    #[test]
    fn a_thread_waiting_for_work_is_not_stalled() {
        let mut watch = Watch::default();
        assert_eq!(watch.check(0, 0, true, 60_000 * MS, 500 * MS), None);
        assert_eq!(watch.check(0, 0, true, 120_000 * MS, 500 * MS), None);
    }
}
