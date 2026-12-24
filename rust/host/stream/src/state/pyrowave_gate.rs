//! When PyroWave, which failed its check, is checked again. A check starts a helper process with
//! a GPU device, and Nightjar asks for the PC's information every few seconds while it is open,
//! so requests are heard less and less often, and a PC that said a lasting no (the runtime or a
//! mode missing, a driver too old) is asked again only once its graphics drivers changed.

use std::time::{Duration, Instant};

pub(super) struct Gate {
    /// The least time from the first failed check to one a device asks for.
    first: Duration,
    /// The longest a device waits, and how often a check runs that nobody asked for.
    longest: Duration,
    /// The least time from the last check to one a device asks for: `first`, then doubled.
    gap: Duration,
    checked: Option<Instant>,
    asked: bool,
    stream_asked: bool,
    /// The graphics cards when the PC said a lasting no.
    lasting: Option<String>,
    /// The graphics cards now; Windows gives one another identity when its driver is replaced.
    pub(super) drivers: fn() -> String,
}

impl Gate {
    pub(super) fn new(first: Duration, longest: Duration, drivers: fn() -> String) -> Self {
        Self {
            first,
            longest,
            gap: first,
            checked: None,
            asked: false,
            stream_asked: false,
            lasting: None,
            drivers,
        }
    }

    #[cfg(test)]
    pub(super) fn was_asked(&self) -> bool {
        self.asked
    }

    /// A paired device asks for the PC's information.
    pub(super) fn ask(&mut self) {
        self.asked = true;
    }

    /// A stream asks for PyroWave, which is not offered: it waits no longer than `first`.
    pub(super) fn stream_asks(&mut self) {
        self.stream_asked = true;
    }

    /// A check failed at `now`; `lasting`: nothing but other drivers can change its answer.
    pub(super) fn failed(&mut self, now: Instant, lasting: bool) {
        if self.checked.is_some() {
            self.gap = (self.gap * 2).min(self.longest);
        }
        self.checked = Some(now);
        (self.asked, self.stream_asked) = (false, false);
        self.lasting = lasting.then(|| (self.drivers)());
    }

    /// Whether the next check is due.
    pub(super) fn due(&mut self, now: Instant) -> bool {
        let Some(checked) = self.checked else {
            return true;
        };
        let since = now.saturating_duration_since(checked);
        let due = since >= self.longest
            || (self.stream_asked && since >= self.first)
            || (self.asked && since >= self.gap);
        if due && self.lasting.as_deref() == Some((self.drivers)().as_str()) {
            // The same answer would come: look at the drivers again after the next wait.
            self.checked = Some(now);
            (self.asked, self.stream_asked) = (false, false);
            return false;
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    const FIRST: Duration = Duration::from_secs(30);
    const LONGEST: Duration = Duration::from_secs(600);
    /// How often Nightjar asks while its home screen is open, at its fastest.
    const EVERY: Duration = Duration::from_millis(1500);

    /// The checks an hour of requests starts, each failing.
    fn an_hour(gate: &mut Gate, lasting: bool) -> u32 {
        let start = Instant::now();
        gate.failed(start, lasting);
        let mut checks = 1;
        for step in 1..=2400 {
            let now = start + EVERY * step;
            gate.ask();
            if gate.due(now) {
                checks += 1;
                gate.failed(now, lasting);
            }
        }
        checks
    }

    #[test]
    fn an_hour_of_requests_starts_a_handful_of_checks() {
        let mut never = Gate::new(FIRST, LONGEST, || "one".into());
        assert_eq!(an_hour(&mut never, true), 1);
        // A failure that may pass: 30 s, 1, 2, 4, 8 min, then every 10.
        let mut again = Gate::new(FIRST, LONGEST, || "one".into());
        assert_eq!(an_hour(&mut again, false), 10);
    }

    #[test]
    fn a_stream_that_asks_waits_no_longer_than_the_first_gap() {
        let start = Instant::now();
        let mut gate = Gate::new(FIRST, LONGEST, || "one".into());
        for check in 0..6 {
            gate.failed(start + LONGEST * check, false);
        }
        let last = start + LONGEST * 5;
        gate.ask();
        assert!(!gate.due(last + FIRST));
        gate.stream_asks();
        assert!(!gate.due(last + FIRST - Duration::from_millis(1)));
        assert!(gate.due(last + FIRST));
    }

    #[test]
    fn a_lasting_no_is_asked_again_once_the_drivers_changed() {
        static DRIVERS: AtomicU32 = AtomicU32::new(0);
        fn drivers() -> String {
            DRIVERS.load(Ordering::Acquire).to_string()
        }
        let start = Instant::now();
        let mut gate = Gate::new(FIRST, LONGEST, drivers);
        gate.failed(start, true);
        gate.stream_asks();
        assert!(!gate.due(start + FIRST));
        assert!(!gate.due(start + LONGEST * 3));
        DRIVERS.store(1, Ordering::Release);
        assert!(gate.due(start + LONGEST * 4));
    }
}
