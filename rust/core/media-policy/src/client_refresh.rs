//! The exact refresh rate of a client's display, in the host's clock.
//!
//! A display's nominal rate is not the rate it runs at: an Odin 2 Portal says 120.00 Hz and
//! latches 119.73 times a second. A game limited to the nominal rate then makes a picture too
//! many every few seconds, and until it is dropped each picture waits longer for its latch.
//!
//! Clients already say, about every 500 ms, how long before the latch their frames were ready
//! (control message 0x5530, [`crate::phase_sync`]). That lead alone moves back and forth, but
//! `send time + lead` always falls on the display's own grid. So for each rate near the nominal
//! one, [`ClientRefresh`] adds up where the reports fall within a refresh of that rate: at the
//! true rate they agree, at any other they spread out.
use crate::framegen::Rate;
use rubylight_protocol::phase_lock::Report;
use std::{
    collections::VecDeque,
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Instant,
};

/// How far from the nominal rate a display may be, in parts per million.
const RANGE_PPM: i64 = 5_000;
/// The refresh rates a measurement can end at, in millihertz: a report names a period of 2.0 to
/// 41.7 ms, and a display may be `RANGE_PPM` off it.
const REFRESH_MHZ: std::ops::RangeInclusive<u32> = 23_860..=502_500;
/// The step between the rates tried: 0.003 Hz at 120 Hz.
const STEP_PPM: i64 = 25;
/// Reports a measurement takes, about 30 s of them.
const REPORTS: u32 = 60;
/// How well the reports have to agree at the best rate, from 0 to 1. Reports without a common
/// rate reach 0.24 at one of the rates tried.
const AGREEMENT: f64 = 0.4;
/// Two measurements in a row this close settle the rate, in parts per million: 0.02 Hz at 120 Hz.
const SETTLED_PPM: u64 = 170;
/// Sent frames remembered: a report covers up to 256.
const FRAMES: usize = 512;

/// Measures one stream's client. Reports of another nominal rate start it over.
///
/// Every frame and every report comes past here, for a result that is needed once. So without a
/// client that reports, and once the rate is settled, both cost an atomic load or two: no lock,
/// no frame remembered, nothing added up.
#[derive(Default)]
pub struct ClientRefresh {
    /// The client reports, so its frames are worth remembering.
    reporting: AtomicBool,
    /// The nominal refresh period the rate is settled for, 0 while it is being measured.
    settled_ns: AtomicU32,
    /// The last measurement nobody took yet in millihertz, else 0.
    found_mhz: AtomicU32,
    sent: Mutex<Sent>,
    /// Never waited for by a frame that leaves, nor by whoever takes the result.
    measuring: Mutex<Measuring>,
}
#[derive(Default)]
struct Sent {
    epoch: Option<Instant>,
    /// When the last frames had left, in seconds since `epoch`.
    at: VecDeque<f64>,
}
#[derive(Default)]
struct Measuring {
    period_ns: u32,
    reports: u32,
    /// For each rate tried, the sum of the reports' unit vectors.
    sums: Vec<(f64, f64)>,
    /// The measurement before, for the same nominal rate.
    last: Option<Rate>,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl ClientRefresh {
    /// A frame has left the host.
    pub fn sent(&self, at: Instant) {
        if !self.reporting() || self.settled_ns.load(Ordering::Relaxed) != 0 {
            return;
        }
        let mut sent = locked(&self.sent);
        let epoch = *sent.epoch.get_or_insert(at);
        if sent.at.len() == FRAMES {
            sent.at.pop_front();
        }
        sent.at
            .push_back(at.saturating_duration_since(epoch).as_secs_f64());
    }

    /// Whether the client reports: from its first report until [`Self::idle`].
    pub fn reporting(&self) -> bool {
        self.reporting.load(Ordering::Relaxed)
    }

    /// The client's reports have stopped, were released or are ignored. What was measured is
    /// forgotten with the next report: that may come from another display of the same nominal rate.
    pub fn idle(&self) {
        self.reporting.store(false, Ordering::Relaxed);
    }

    /// The display's rate, once for each complete measurement.
    pub fn take(&self) -> Option<Rate> {
        if self.found_mhz.load(Ordering::Relaxed) == 0 {
            return None;
        }
        let found = self.found_mhz.swap(0, Ordering::Relaxed);
        (found != 0).then_some(Rate(found))
    }

    /// Takes a report. [`Self::take`] has the rate when it completes a measurement. The next one
    /// starts right after it, until two in a row agree: then the rate is settled for as long as
    /// the client goes on reporting the same nominal one.
    pub fn report(&self, report: &Report) {
        let resumed = !self.reporting.swap(true, Ordering::Relaxed);
        let settled = self.settled_ns.load(Ordering::Relaxed);
        if !resumed && settled != 0 && settled == report.period_ns {
            return;
        }
        if resumed || settled != 0 {
            // No frames were remembered for this report. The previous display's last
            // measurement may still be waiting for the video thread to collect it.
            self.found_mhz.store(0, Ordering::Relaxed);
            *locked(&self.measuring) = Measuring::default();
            locked(&self.sent).at.clear();
            self.settled_ns.store(0, Ordering::Relaxed);
            return;
        }
        let window: Vec<f64> = {
            let sent = locked(&self.sent);
            let frames = usize::from(report.frames).min(sent.at.len());
            sent.at.range(sent.at.len() - frames..).copied().collect()
        };
        let mut measuring = locked(&self.measuring);
        if measuring.period_ns != report.period_ns {
            self.found_mhz.store(0, Ordering::Relaxed);
        }
        let Some(rate) = measuring.measure(report, &window) else {
            return;
        };
        self.found_mhz.store(rate.0, Ordering::Relaxed);
        let agrees = measuring.last.replace(rate).is_some_and(|last| {
            u64::from(last.0.abs_diff(rate.0)) * 1_000_000 <= u64::from(rate.0) * SETTLED_PPM
        });
        if agrees {
            self.settled_ns.store(report.period_ns, Ordering::Relaxed);
        }
    }
}

impl Measuring {
    /// Takes a report on the frames that left at `sent`.
    fn measure(&mut self, report: &Report, sent: &[f64]) -> Option<Rate> {
        if report.period_ns == 0 {
            return None;
        }
        if report.period_ns != self.period_ns {
            self.period_ns = report.period_ns;
            self.last = None;
            self.restart();
        }
        // Frames ready at any time within a refresh say nothing about the latch.
        if sent.len() < 8 || report.spread_ns > report.period_ns / 4 * 3 {
            return None;
        }
        // The report's lead is its early edge; the middle of the frames is half the spread later.
        let lead = (f64::from(report.lead_ns) + f64::from(report.spread_ns) / 2.) / 1e9;
        let nominal = 1e9 / f64::from(report.period_ns);
        let mut places = vec![(0., 0.); self.sums.len()];
        for at in sent {
            // The rates are evenly spaced, and so are the places of a frame at them: two angles
            // give them all, where an angle for each rate took thousands for a report.
            let turn = std::f64::consts::TAU * (at + lead);
            let (mut sin, mut cos) = (turn * rate_at(nominal, 0)).sin_cos();
            let (step_sin, step_cos) =
                (turn * (rate_at(nominal, 1) - rate_at(nominal, 0))).sin_cos();
            for (x, y) in &mut places {
                *x += cos;
                *y += sin;
                (sin, cos) = (
                    sin * step_cos + cos * step_sin,
                    cos * step_cos - sin * step_sin,
                );
            }
        }
        for (sum, (x, y)) in self.sums.iter_mut().zip(places) {
            let length = x.hypot(y);
            if length > 0. {
                sum.0 += x / length;
                sum.1 += y / length;
            }
        }
        self.reports += 1;
        if self.reports < REPORTS {
            return None;
        }
        let best = self
            .sums
            .iter()
            .map(|(x, y)| x.hypot(*y) / f64::from(self.reports))
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let last = self.sums.len() - 1;
        self.restart();
        best.filter(|(index, agreement)| *agreement >= AGREEMENT && *index > 0 && *index < last)
            .map(|(index, _)| Rate((rate_at(nominal, index) * 1000.).round() as u32))
    }

    /// Forgets the reports so far.
    fn restart(&mut self) {
        self.reports = 0;
        self.sums.clear();
        self.sums
            .resize((2 * RANGE_PPM / STEP_PPM + 1) as usize, (0., 0.));
    }
}

fn rate_at(nominal: f64, index: usize) -> f64 {
    nominal * (1. + (index as i64 * STEP_PPM - RANGE_PPM) as f64 / 1e6)
}

/// A refresh rate kept from an earlier stream, where a measurement can have ended at it. Anything
/// else is damaged: 1197.3 Hz would pass for a tenfold 119.73.
pub fn kept_refresh(mhz: u64) -> Option<Rate> {
    let mhz = u32::try_from(mhz).ok()?;
    REFRESH_MHZ.contains(&mhz).then_some(Rate(mhz))
}

/// How far (millihertz) [`exact_rate`] can be from `stream`.
pub(crate) fn farthest(stream: u32) -> u32 {
    (u64::from(stream) * RANGE_PPM.unsigned_abs() / 1_000_000) as u32
}

/// The rate that gives a display refreshing at `refresh` one picture for each of its refreshes,
/// or for every second, third and so on, as `stream` asks: 119.73 for 120 fps on a display of
/// 119.73 Hz, 59.87 for 60 fps. `stream` itself where no such rate is within half a percent.
pub fn exact_rate(stream: Rate, refresh: Rate) -> Rate {
    let (asked, shown) = (u64::from(stream.0), u64::from(refresh.0));
    let every = (shown + asked / 2) / asked.max(1);
    if every == 0 {
        return stream;
    }
    let exact = (shown + every / 2) / every;
    let near = exact.abs_diff(asked) * 1_000_000 <= asked * RANGE_PPM.unsigned_abs();
    match u32::try_from(exact) {
        Ok(exact) if near => Rate(exact),
        _ => stream,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// The first measurement of [`stream`] in 40 s.
    fn measure(fps: f64, refresh: f64, nominal: f64, jitter_ms: f64) -> Option<Rate> {
        let measured = ClientRefresh::default();
        stream(&measured, (fps, refresh, nominal), jitter_ms, 40., |_| {
            measured.take()
        })
    }

    /// `seconds` of a stream of `fps` to a display latching `refresh` times a second that says
    /// `nominal`, with up to `jitter_ms` of delay on each frame. Ends when `reported`, called
    /// after each report, has something.
    fn stream<T>(
        measured: &ClientRefresh,
        (fps, refresh, nominal): (f64, f64, f64),
        jitter_ms: f64,
        seconds: f64,
        mut reported: impl FnMut(&Report) -> Option<T>,
    ) -> Option<T> {
        let start = Instant::now();
        let (latch, period) = (1. / refresh, 1e9 / nominal);
        let mut seed = 7_u32;
        let mut window = Vec::new();
        for frame in 0..(fps * seconds) as u32 {
            let at = f64::from(frame) / fps;
            measured.sent(start + Duration::from_secs_f64(at));
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let ready = at + 0.012 + jitter_ms / 1e3 * f64::from(seed >> 16) / 65_536.;
            window.push(((ready / latch).ceil() * latch - ready) * 1e9);
            if window.len() as f64 >= fps / 2. {
                // As the client does it: around the circular mean, 10th to 90th percentile.
                let turn = std::f64::consts::TAU / period;
                let (y, x) = window.iter().fold((0., 0.), |(y, x), slack| {
                    (y + (slack * turn).sin(), x + (slack * turn).cos())
                });
                let centre = f64::atan2(y, x) / turn;
                let mut around: Vec<f64> = window
                    .iter()
                    .map(|slack| (slack - centre + period * 1.5).rem_euclid(period) - period / 2.)
                    .collect();
                around.sort_by(f64::total_cmp);
                let (low, high) = (around[around.len() / 10], around[around.len() * 9 / 10]);
                let report = Report {
                    frames: window.len() as u16,
                    period_ns: period as u32,
                    lead_ns: (centre + low) as i32,
                    spread_ns: (high - low) as u32,
                };
                window.clear();
                measured.report(&report);
                let done = reported(&report);
                if done.is_some() {
                    return done;
                }
            }
        }
        None
    }

    #[test]
    fn the_rate_a_display_runs_at_is_found_next_to_the_one_it_says() {
        for (fps, refresh, nominal) in [
            (120., 119.73, 120.),
            (119.73, 119.73, 120.),
            (60., 119.73, 120.),
            (60., 59.94, 60.),
            (90., 90.2, 90.),
        ] {
            let Rate(found) = measure(fps, refresh, nominal, 3.).expect("a measurement");
            assert!(
                (f64::from(found) / 1000. - refresh).abs() < 0.02,
                "{fps} fps on {refresh} Hz gave {found} mHz"
            );
        }
    }

    #[test]
    fn frames_that_come_at_any_time_measure_nothing() {
        assert_eq!(measure(120., 119.73, 120., 40.), None);
    }

    /// Runs `work` while both locks are held: it returns only if it takes neither.
    fn takes_no_lock(measured: &ClientRefresh, work: impl FnOnce() + Send) {
        let sent = locked(&measured.sent);
        let measuring = locked(&measured.measuring);
        let (done, finished) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                work();
                let _ = done.send(());
            });
            let free = finished.recv_timeout(Duration::from_secs(5)).is_ok();
            // Lets a thread that waits for one of them end, so that the test can fail.
            drop((sent, measuring));
            assert!(free, "a lock was waited for");
        });
    }

    #[test]
    fn a_client_that_does_not_report_costs_no_lock_and_no_memory() {
        let measured = ClientRefresh::default();
        let now = Instant::now();
        takes_no_lock(&measured, || {
            measured.sent(now);
            assert_eq!(measured.take(), None);
        });
        assert!(locked(&measured.sent).at.is_empty());

        // From its first report on its frames are remembered, until it stops.
        let report = Report {
            frames: 60,
            period_ns: 8_333_333,
            lead_ns: 0,
            spread_ns: 0,
        };
        measured.report(&report);
        measured.sent(now);
        assert_eq!(locked(&measured.sent).at.len(), 1);
        measured.idle();
        takes_no_lock(&measured, || measured.sent(now));
        assert_eq!(locked(&measured.sent).at.len(), 1);
        // Frames from before the pause are not those of the first report after it.
        measured.report(&report);
        assert!(locked(&measured.sent).at.is_empty());
    }

    #[test]
    fn a_settled_rate_costs_no_lock_until_the_display_names_another() {
        let measured = ClientRefresh::default();
        let mut found = Vec::new();
        let display = (120., 119.73, 120.);
        let report = stream(&measured, display, 3., 90., |report| {
            found.extend(measured.take());
            (measured.settled_ns.load(Ordering::Relaxed) != 0).then_some(*report)
        })
        .expect("a settled rate");
        assert_eq!(found.len(), 2, "two measurements that agree");

        let frames = locked(&measured.sent).at.len();
        takes_no_lock(&measured, || {
            for _ in 0..1000 {
                measured.sent(Instant::now());
                measured.report(&report);
                assert_eq!(measured.take(), None);
            }
        });
        assert_eq!(locked(&measured.sent).at.len(), frames);
        assert_eq!(locked(&measured.measuring).reports, 0);

        // The display went to 60 Hz, which has an exact rate of its own.
        let Rate(slower) = stream(&measured, (60., 59.94, 60.), 3., 40., |_| measured.take())
            .expect("a measurement");
        assert!(slower.abs_diff(59_940) < 20, "{slower} mHz");
    }

    #[test]
    fn a_new_display_discards_an_uncollected_measurement() {
        for (pause, settled) in [(false, false), (false, true), (true, false)] {
            let measured = ClientRefresh::default();
            let mut last = stream(&measured, (120., 119.73, 120.), 3., 90., |report| {
                (measured.found_mhz.load(Ordering::Relaxed) != 0
                    && (measured.settled_ns.load(Ordering::Relaxed) != 0) == settled)
                    .then_some(*report)
            })
            .expect("a completed measurement");
            if pause {
                measured.idle();
            } else {
                last.period_ns = 16_666_666;
                last.frames = 30;
            }
            measured.report(&last);
            assert_eq!(measured.take(), None, "pause: {pause}");
        }
    }

    #[test]
    fn a_pause_forgets_the_reports_before_it() {
        let measured = ClientRefresh::default();
        let display = (120., 119.73, 120.);
        let reports = || locked(&measured.measuring).reports;
        let last = stream(&measured, display, 3., 40., |report| {
            (reports() == REPORTS - 1).then_some(*report)
        })
        .expect("all reports of a measurement but one");
        measured.idle();
        measured.report(&last);
        assert_eq!((measured.take(), reports()), (None, 0));
        // From here on it takes a whole measurement again.
        let mut taken = 0;
        stream(&measured, display, 3., 40., |_| {
            taken += 1;
            measured.take()
        })
        .expect("a measurement");
        assert_eq!(taken, REPORTS);
    }

    #[test]
    fn another_display_of_the_same_nominal_rate_is_measured_after_a_pause() {
        let measured = ClientRefresh::default();
        let settled = || measured.settled_ns.load(Ordering::Relaxed) != 0;
        let settle = |refresh| {
            let mut found = Vec::new();
            stream(&measured, (120., refresh, 120.), 3., 90., |_| {
                found.extend(measured.take());
                settled().then_some(())
            })
            .expect("a settled rate");
            found
        };
        settle(119.73);
        measured.idle();
        // The new display is not settled by its first report, nor by agreeing with the old one.
        let found = settle(119.90);
        assert_eq!(found.len(), 2, "{found:?}");
        for Rate(mhz) in found {
            assert!(mhz.abs_diff(119_900) < 20, "{mhz} mHz");
        }
        measured.idle();
        assert_eq!(settle(119.90).len(), 2, "the same rate again");
    }

    #[test]
    fn measurements_that_disagree_do_not_settle() {
        let measured = ClientRefresh::default();
        for refresh in [119.73, 119.90] {
            stream(&measured, (120., refresh, 120.), 3., 40., |_| {
                measured.take()
            })
            .expect("a measurement");
            assert_eq!(measured.settled_ns.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn only_a_rate_that_can_be_measured_is_taken_from_an_earlier_stream() {
        // The ends of what a report's period and the rates tried allow.
        let last = (2 * RANGE_PPM / STEP_PPM) as usize;
        for (period_ns, index) in [(2_000_000., last), (41_700_000., 0)] {
            let mhz = (rate_at(1e9 / period_ns, index) * 1000.).round() as u32;
            assert_eq!(kept_refresh(mhz.into()), Some(Rate(mhz)));
        }
        assert_eq!(kept_refresh(119_730), Some(Rate(119_730)));
        for damaged in [0, 1, 1_197_300, u64::from(u32::MAX), u64::MAX] {
            assert_eq!(kept_refresh(damaged), None, "{damaged}");
        }
    }

    #[test]
    fn no_rate_overflows() {
        let most = Rate(u32::MAX);
        assert_eq!(exact_rate(most, most), most);
        assert_eq!(exact_rate(most, Rate(1)), most);
        assert_eq!(exact_rate(Rate(0), most), Rate(0));
        for stream in [1, 60_000, 120_000, 1_000_000].map(Rate) {
            let Rate(exact) = exact_rate(stream, most);
            assert!(exact.abs_diff(stream.0) <= stream.0 / 200, "{stream:?}");
        }
    }

    #[test]
    fn a_stream_gets_the_displays_rate_or_an_even_part_of_it() {
        let refresh = Rate(119_730);
        assert_eq!(exact_rate(Rate(120_000), refresh), refresh);
        assert_eq!(exact_rate(Rate(60_000), refresh), Rate(59_865));
        assert_eq!(exact_rate(Rate(30_000), refresh), Rate(29_933));
        // No even part of the display's rate is near these.
        assert_eq!(exact_rate(Rate(90_000), refresh), Rate(90_000));
        assert_eq!(exact_rate(Rate(144_000), refresh), Rate(144_000));
        assert_eq!(exact_rate(Rate(0), refresh), Rate(0));
    }
}
