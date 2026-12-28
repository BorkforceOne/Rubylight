//! Counts what the copier submits and keeps the newest timed one, RGB copies and conversions apart.
//! A conversion does other work than a copy, so neither may make the other look slow. GPU-independent,
//! so the protocol crate's ordinary tests run it too.

/// A submission whose time is awaited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    converts: bool,
    count: u32,
}

#[derive(Debug, Default)]
pub(super) struct Kind {
    submitted: u32,
    /// The ordinal and microseconds of the newest finished sample.
    pub(super) newest: Option<(u32, u32)>,
}

#[derive(Debug, Default)]
pub struct Runs {
    pub(super) copies: Kind,
    conversions: Kind,
}

impl Runs {
    fn kind(&mut self, converts: bool) -> &mut Kind {
        if converts {
            &mut self.conversions
        } else {
            &mut self.copies
        }
    }

    /// One more submission, timed or not. Ordinals wrap and are never `0`.
    pub fn submitted(&mut self, converts: bool) -> Sample {
        let kind = self.kind(converts);
        kind.submitted = kind.submitted.wrapping_add(1).max(1);
        Sample {
            converts,
            count: kind.submitted,
        }
    }

    pub fn finished(&mut self, sample: Sample, micros: u32) {
        self.kind(sample.converts).newest = Some((sample.count, micros));
    }

    /// The ordinal and microseconds of the newest finished sample of this kind.
    pub fn newest(&self, converts: bool) -> Option<(u32, u32)> {
        if converts {
            self.conversions.newest
        } else {
            self.copies.newest
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversions_and_copies_never_share_a_count_or_a_time() {
        let mut runs = Runs::default();
        assert_eq!((runs.newest(false), runs.newest(true)), (None, None));
        let copy = runs.submitted(false);
        let slow = runs.submitted(true);
        runs.submitted(true);
        let next = runs.submitted(true);
        runs.finished(slow, 30_000);
        assert_eq!(
            (runs.newest(false), runs.newest(true)),
            (None, Some((1, 30_000)))
        );
        runs.finished(copy, 300);
        runs.finished(next, 31_000);
        assert_eq!(runs.newest(false), Some((1, 300)));
        assert_eq!(runs.newest(true), Some((3, 31_000)));
        // Copies go on where they were, not where the conversions are.
        let copy = runs.submitted(false);
        runs.finished(copy, 310);
        assert_eq!(runs.newest(false), Some((2, 310)));
    }

    #[test]
    fn an_ordinal_wraps_past_zero() {
        let mut runs = Runs::default();
        runs.copies.submitted = u32::MAX;
        let sample = runs.submitted(false);
        runs.finished(sample, 1);
        assert_eq!(runs.newest(false), Some((1, 1)));
    }
}
