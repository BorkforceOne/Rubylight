//! How long keyboard, mouse, touch and pen input waits in the host: from the
//! control worker reading a pass's first datagram to its input being injected,
//! and what can hold that worker up unseen (a virtual device driver call, a long
//! pass), for the 5 s `stream timings` line.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Samples one window keeps for its percentiles; a 1000 Hz mouse fills 5000 in
/// 5 s. Later passes still count and still set the maximum.
const SAMPLES: usize = 8192;

#[derive(Debug, Default)]
pub struct InputLatency {
    /// Microseconds, one per pass that injected input.
    samples: Vec<u32>,
    passes: u64,
    max_us: u32,
}

/// One window: p50/p99/max in milliseconds, and the passes it saw.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Summary {
    pub passes: u64,
    pub p50_ms: f64,
    pub p99_ms: f64,
    pub max_ms: f64,
}

impl std::fmt::Display for Summary {
    /// As the stage fields of the same line: `p50/p99/max`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:.2}/{:.2}/{:.2}",
            self.p50_ms, self.p99_ms, self.max_ms
        )
    }
}

impl InputLatency {
    /// A pass that injected input `waited` after its first datagram was read.
    pub fn record(&mut self, waited: Duration) {
        let us = u32::try_from(waited.as_micros()).unwrap_or(u32::MAX);
        self.passes += 1;
        self.max_us = self.max_us.max(us);
        if self.samples.len() < SAMPLES {
            self.samples.push(us);
        }
    }

    /// The reporter keeps an empty window to exchange for the control worker's.
    /// Grow its buffer and sort the completed window outside the worker's lock.
    pub fn take_from(&mut self, recording: &Mutex<Self>) -> Summary {
        debug_assert_eq!(self.passes, 0);
        self.samples.reserve(SAMPLES);
        std::mem::swap(self, &mut *recording.lock().unwrap());
        self.take()
    }

    /// The window since the last call; the next starts empty.
    pub fn take(&mut self) -> Summary {
        let samples = &mut self.samples;
        samples.sort_unstable();
        let at = |percent: usize| {
            samples
                .get(samples.len().saturating_sub(1) * percent / 100)
                .map_or(0., |us| f64::from(*us) / 1000.)
        };
        let summary = Summary {
            passes: self.passes,
            p50_ms: at(50),
            p99_ms: at(99),
            max_ms: f64::from(self.max_us) / 1000.,
        };
        samples.clear();
        self.passes = 0;
        self.max_us = 0;
        summary
    }
}

/// A virtual device whose driver takes input through a synchronous call.
#[derive(Debug, Clone, Copy)]
pub enum Device {
    Keyboard,
    Mouse,
    Touchpad,
    Gamepad,
}

/// The longest call into each [`Device`]'s driver since the last [`DriverCalls::take`],
/// without a lock or an allocation.
#[derive(Debug, Default)]
pub struct DriverCalls([AtomicU32; 4]);

/// This process's driver calls, from every thread that sends input. The control worker takes
/// them once a pass.
pub static DRIVER_CALLS: DriverCalls = DriverCalls::new();

/// The longest call per [`Device`] in microseconds, in its order.
pub type LongestCalls = [u32; 4];

fn micros(time: Duration) -> u32 {
    u32::try_from(time.as_micros()).unwrap_or(u32::MAX)
}

/// The value so far, leaving 0. Mostly there is none, which costs a load only.
fn take_max(max: &AtomicU32) -> u32 {
    if max.load(Ordering::Relaxed) == 0 {
        return 0;
    }
    max.swap(0, Ordering::Relaxed)
}

impl DriverCalls {
    pub const fn new() -> Self {
        Self([const { AtomicU32::new(0) }; 4])
    }

    /// Runs a call into `device`'s driver and keeps its time if it is the longest.
    pub fn timed<T>(&self, device: Device, call: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let result = call();
        self.0[device as usize].fetch_max(micros(start.elapsed()), Ordering::Relaxed);
        result
    }

    pub fn take(&self) -> LongestCalls {
        self.0.each_ref().map(take_max)
    }
}

/// What may have held up a session's input in one window: the control worker's longest pass,
/// which every client shares, and the longest driver calls.
#[derive(Debug, Default)]
pub struct ControlStalls {
    pass_us: AtomicU32,
    calls: DriverCalls,
}

impl ControlStalls {
    /// One pass of the control worker, without its wait, and the driver calls that ended since
    /// the pass before.
    pub fn record(&self, pass: Duration, calls: LongestCalls) {
        self.pass_us.fetch_max(micros(pass), Ordering::Relaxed);
        for (longest, call) in self.calls.0.iter().zip(calls) {
            if call > 0 {
                longest.fetch_max(call, Ordering::Relaxed);
            }
        }
    }

    /// The window since the last call; the next starts empty.
    pub fn take(&self) -> StallSummary {
        StallSummary {
            pass_ms: f64::from(take_max(&self.pass_us)) / 1000.,
            calls: self.calls.take(),
        }
    }
}

/// One window of [`ControlStalls`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StallSummary {
    pub pass_ms: f64,
    calls: LongestCalls,
}

impl std::fmt::Display for StallSummary {
    /// The driver calls in milliseconds: `keyboard/mouse/touchpad/gamepad`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let [keyboard, mouse, touchpad, gamepad] = self.calls.map(|us| f64::from(us) / 1000.);
        write!(f, "{keyboard:.2}/{mouse:.2}/{touchpad:.2}/{gamepad:.2}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_reports_the_longest_pass_and_driver_calls_then_starts_empty() {
        let calls = DriverCalls::new();
        assert_eq!(calls.timed(Device::Mouse, || 7), 7);
        calls.timed(Device::Gamepad, || {
            std::thread::sleep(Duration::from_millis(5));
        });
        calls.timed(Device::Gamepad, || ());
        let longest = calls.take();
        assert!(longest[Device::Gamepad as usize] >= 5_000, "{longest:?}");
        assert_eq!(longest[Device::Keyboard as usize], 0);
        assert_eq!(calls.take(), [0; 4]);

        let stalls = ControlStalls::default();
        stalls.record(Duration::from_millis(21), [0, 20_500, 0, 90]);
        stalls.record(Duration::from_micros(40), [35, 30, 0, 0]);
        let summary = stalls.take();
        assert_eq!(summary.pass_ms, 21.0);
        assert_eq!(summary.to_string(), "0.04/20.50/0.00/0.09");
        assert_eq!(stalls.take().to_string(), "0.00/0.00/0.00/0.00");
        assert_eq!(stalls.take().pass_ms, 0.);
    }

    #[test]
    fn a_window_reports_percentiles_and_the_maximum_then_starts_empty() {
        let mut latency = InputLatency::default();
        assert_eq!(latency.take(), Summary::default());
        assert_eq!(latency.take().to_string(), "0.00/0.00/0.00");
        for us in (1..=100).rev() {
            latency.record(Duration::from_micros(us * 10));
        }
        let summary = latency.take();
        assert_eq!(summary.passes, 100);
        assert_eq!(summary.p50_ms, 0.5);
        assert_eq!(summary.p99_ms, 0.99);
        assert_eq!(summary.max_ms, 1.0);
        assert_eq!(summary.to_string(), "0.50/0.99/1.00");
        assert_eq!(latency.take(), Summary::default());
    }

    #[test]
    fn reporter_exchanges_whole_windows_and_reuses_both_buffers() {
        let mut active = InputLatency::default();
        let mut reporter = InputLatency::default();
        for us in (1..=SAMPLES).rev() {
            active.record(Duration::from_micros(us as u64));
        }
        active.record(Duration::from_millis(21));
        let first = active.samples.as_ptr();
        let recording = Mutex::new(active);
        let window = reporter.take_from(&recording);
        assert_eq!(window.passes, SAMPLES as u64 + 1);
        assert_eq!(window.p50_ms, 4.096);
        assert_eq!(window.max_ms, 21.0);
        assert_eq!(reporter.samples.as_ptr(), first);
        let second = {
            let mut active = recording.lock().unwrap();
            assert!(active.samples.capacity() >= SAMPLES);
            active.record(Duration::from_micros(50));
            active.samples.as_ptr()
        };
        let next = reporter.take_from(&recording);
        assert_eq!(next.passes, 1);
        assert_eq!(next.p99_ms, 0.05);
        assert_eq!(next.max_ms, 0.05);
        assert_eq!(recording.lock().unwrap().samples.as_ptr(), first);
        assert_eq!(reporter.samples.as_ptr(), second);
        assert_eq!(reporter.take_from(&recording), Summary::default());
    }

    #[test]
    fn passes_past_the_sample_cap_still_count_and_set_the_maximum() {
        let mut latency = InputLatency::default();
        for _ in 0..SAMPLES {
            latency.record(Duration::from_micros(100));
        }
        latency.record(Duration::from_millis(21));
        let summary = latency.take();
        assert_eq!(summary.passes, SAMPLES as u64 + 1);
        assert_eq!(summary.p99_ms, 0.1);
        assert_eq!(summary.max_ms, 21.0);
    }
}
