//! Time limits that count only while the PC is awake.
//!
//! The console and the workers wait for each other's answers with a limit. If the PC falls
//! asleep between a question and its answer, both go on where they were once it wakes, and the
//! answer still belongs to the question. On Windows an `Instant` would count the sleep too and
//! end the workstation for an answer that is only seconds late. How long a check counts is
//! still measured with an `Instant`: after sleep everything is checked anew.

use std::{ops::Add, time::Duration};

/// A moment, as the time the PC was awake before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Awake(Duration);

impl Awake {
    pub fn now() -> Self {
        Self(awake())
    }

    pub fn elapsed(self) -> Duration {
        awake().saturating_sub(self.0)
    }
}

impl Add<Duration> for Awake {
    type Output = Self;

    fn add(self, time: Duration) -> Self {
        Self(self.0 + time)
    }
}

#[cfg(windows)]
fn awake() -> Duration {
    unsafe extern "system" {
        fn QueryUnbiasedInterruptTime(time: *mut u64) -> i32;
    }
    let mut hundred_ns = 0u64;
    // SAFETY: Writes one local number. It fails only for a null pointer.
    unsafe { QueryUnbiasedInterruptTime(&mut hundred_ns) };
    Duration::from_nanos(hundred_ns.saturating_mul(100))
}

/// Elsewhere an `Instant` stands still during sleep.
#[cfg(not(windows))]
fn awake() -> Duration {
    use std::{sync::OnceLock, time::Instant};
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_runs_like_a_clock_while_the_pc_is_awake() {
        let start = Awake::now();
        let real = std::time::Instant::now();
        std::thread::sleep(Duration::from_millis(120));
        // Windows counts in steps of up to 16 ms.
        let step = Duration::from_millis(16);
        assert!(start.elapsed() + step >= Duration::from_millis(120));
        assert!(start.elapsed() <= real.elapsed() + step);
        assert!(Awake::now() > start && Awake::now() < start + Duration::from_secs(60));
    }
}
