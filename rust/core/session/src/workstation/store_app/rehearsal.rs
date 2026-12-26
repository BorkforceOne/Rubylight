//! The host's own check that Windows lets a Store app exist at the PC and in Work at once.
//!
//! Some packages refuse every start that does not come from Windows itself, and nothing in their
//! manifest says so. So the host creates a copy on each side before it offers the app, whichever
//! first. No copy ever runs, and none is left behind.

use std::fmt::Debug;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Pc,
    Work,
}

/// Where the copies are made. Each side has room for one.
pub trait Stage {
    /// Ends the check, unlike a copy that Windows refuses.
    type Lost: Debug;
    fn create(&mut self, side: Side) -> Result<Result<(), Refused>, Self::Lost>;
    /// End the copy of this side, if there is one.
    fn end(&mut self, side: Side) -> Result<(), Self::Lost>;
    /// Give Windows a moment after a refusal.
    fn pause(&mut self);
}

/// Windows did not create a copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused {
    pub side: Side,
    /// Windows' number.
    pub status: Option<i32>,
}

/// Whether both sides can have a copy, in both orders. One refusal can come from an update or a
/// scanner, so only a second one counts.
pub fn rehearse<S: Stage>(stage: &mut S) -> Result<Result<(), Refused>, S::Lost> {
    for order in [[Side::Work, Side::Pc], [Side::Pc, Side::Work]] {
        let mut result = one_order(stage, order)?;
        if result.is_err() {
            stage.pause();
            result = one_order(stage, order)?;
        }
        if result.is_err() {
            return Ok(result);
        }
    }
    Ok(Ok(()))
}

fn one_order<S: Stage>(stage: &mut S, order: [Side; 2]) -> Result<Result<(), Refused>, S::Lost> {
    let mut result = Ok(Ok(()));
    for side in order {
        if matches!(result, Ok(Ok(()))) {
            result = stage.create(side);
        }
    }
    // Both, even without a copy: what a refused request left behind goes too.
    let ended = order.map(|side| stage.end(side));
    ended.into_iter().collect::<Result<(), _>>()?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use Side::{Pc, Work};

    /// Windows as a test needs it: how it answers the copies one after the other.
    #[derive(Default)]
    struct Windows {
        /// Refused beside a copy of the other side.
        second: Option<Side>,
        /// Refused always.
        never: Option<Side>,
        /// The next this many are refused.
        busy: usize,
        lost: bool,
        unconfirmed: Option<Side>,
        open: Vec<Side>,
        created: Vec<(Side, bool)>,
        pauses: usize,
    }

    impl Stage for Windows {
        type Lost = &'static str;
        fn create(&mut self, side: Side) -> Result<Result<(), Refused>, Self::Lost> {
            assert!(!self.open.contains(&side));
            if self.lost {
                return Err("worker lost");
            }
            let busy = self.busy > 0;
            self.busy = self.busy.saturating_sub(1);
            let beside = !self.open.is_empty();
            if busy || self.never == Some(side) || (beside && self.second == Some(side)) {
                let status = Some(5);
                return Ok(Err(Refused { side, status }));
            }
            self.open.push(side);
            self.created.push((side, beside));
            Ok(Ok(()))
        }
        fn end(&mut self, side: Side) -> Result<(), Self::Lost> {
            self.open.retain(|open| *open != side);
            if self.unconfirmed == Some(side) {
                return Err("unconfirmed exit");
            }
            Ok(())
        }
        fn pause(&mut self) {
            assert!(self.open.is_empty(), "nothing is left while it waits");
            self.pauses += 1;
        }
    }

    #[test]
    fn an_unconfirmed_exit_ends_both_sides_without_trying_another_copy() {
        for side in [Pc, Work] {
            for busy in [0, 1] {
                let mut windows = Windows {
                    unconfirmed: Some(side),
                    busy,
                    ..Default::default()
                };
                assert_eq!(rehearse(&mut windows), Err("unconfirmed exit"));
                assert!(windows.open.is_empty());
                assert_eq!(windows.pauses, 0);
                assert_eq!(windows.created.len(), if busy == 0 { 2 } else { 0 });
            }
        }
    }

    #[test]
    fn an_app_passes_only_when_each_side_can_be_the_second() {
        let mut windows = Windows::default();
        assert_eq!(rehearse(&mut windows), Ok(Ok(())));
        assert_eq!(
            windows.created,
            [(Work, false), (Pc, true), (Pc, false), (Work, true)]
        );
        assert!(windows.open.is_empty() && windows.pauses == 0);
        for side in [Pc, Work] {
            for (second, never) in [(Some(side), None), (None, Some(side))] {
                let mut windows = Windows {
                    second,
                    never,
                    ..Default::default()
                };
                let status = Some(5);
                assert_eq!(rehearse(&mut windows), Ok(Err(Refused { side, status })));
                assert!(windows.open.is_empty(), "nothing is left behind");
                assert_eq!(windows.pauses, 1);
            }
        }
    }

    #[test]
    fn one_refusal_is_tried_again() {
        let mut windows = Windows {
            busy: 1,
            ..Default::default()
        };
        assert_eq!(rehearse(&mut windows), Ok(Ok(())));
        assert_eq!(windows.pauses, 1);
        let mut windows = Windows {
            busy: 2,
            ..Default::default()
        };
        assert!(rehearse(&mut windows).unwrap().is_err());
    }

    #[test]
    fn a_lost_worker_is_no_answer_of_windows() {
        let mut windows = Windows {
            lost: true,
            ..Default::default()
        };
        assert_eq!(rehearse(&mut windows), Err("worker lost"));
        assert_eq!(windows.pauses, 0);
    }
}
