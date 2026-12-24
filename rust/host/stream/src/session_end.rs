//! Shutting down for the end of the Windows session.
//!
//! When Windows shuts down it ends the console session's processes, the host among them,
//! before the service hears of the shutdown. Without this the host died mid-stream: clients
//! waited out their connection timeout, forwarded USB devices failed instead of detaching,
//! and an active Exclusive virtual display left physical monitors un-restored until the next
//! boot while Explorer saved shrunk icon positions. The session-end window
//! (butterpollo_win_io::session_end) asks the host's normal shutdown to run and holds Windows'
//! reply until that shutdown has taken every [`Step`], for at most [`WAIT`]. The service's stop
//! takes the same path, and whichever comes first runs it, once.
use std::{
    sync::{Condvar, Mutex, OnceLock},
    time::{Duration, Instant},
};
use tokio::sync::Notify;

/// How long the session-end window holds Windows back. A program without a visible window, as the
/// host is one, has five seconds to answer WM_ENDSESSION and is ended then (Microsoft's
/// "Application Shutdown Changes in Windows Vista").
pub const WAIT: Duration = Duration::from_millis(4500);

/// What the shutdown waits for before Windows may end the host, in this order. A new wait there
/// needs a step here: `server.rs` has a test for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The connected clients hear that the host stops.
    Clients,
    McpBridge,
    /// The streams' threads give back capture, encoder and displays.
    Streams,
    /// The monitors come back, the virtual displays go.
    Displays,
    /// The virtual mouse, touchpad and keyboard go, one after the other: with the process they
    /// would all go at once (#362). Once the displays are back.
    InputDevices,
    /// The displays once more, if they needed longer than their time: the devices seldom need all
    /// of theirs, and monitors that stay off are the worse fault.
    LateDisplays,
}
impl Step {
    pub const ORDER: [Self; 6] = [
        Self::Clients,
        Self::McpBridge,
        Self::Streams,
        Self::Displays,
        Self::InputDevices,
        Self::LateDisplays,
    ];
    /// The most it takes when only the host stops.
    const fn usual(self) -> Duration {
        Duration::from_secs(match self {
            Self::Clients => 1,
            Self::McpBridge => 2,
            Self::Streams | Self::Displays => 5,
            Self::InputDevices => 3,
            // The host goes on for seconds.
            Self::LateDisplays => 0,
        })
    }
    /// What it has for certain when Windows ends the session, however long the ones before it
    /// took. Together they are [`WAIT`]. Work between two steps comes off the next one's time.
    const fn certain(self) -> Duration {
        Duration::from_millis(match self {
            Self::Clients => 500,
            Self::McpBridge => 250,
            Self::Streams => 750,
            Self::Displays => 1750,
            Self::InputDevices => 1250,
            Self::LateDisplays => 0,
        })
    }
    /// The most it takes when Windows began to end the session `gone` ago: all that is left but
    /// what the steps after it have for certain.
    fn at_session_end(self, gone: Duration) -> Duration {
        let after: Duration = Self::ORDER
            .into_iter()
            .skip_while(|step| *step != self)
            .skip(1)
            .map(Self::certain)
            .sum();
        WAIT.saturating_sub(after + gone)
    }
}

#[derive(Default)]
pub struct SessionEnd {
    /// When Windows began to end the session.
    requested: OnceLock<Instant>,
    wake: Notify,
    told: Mutex<bool>,
    told_changed: Condvar,
}
impl SessionEnd {
    /// Windows ends the session: asks for the shutdown, the first time only, and waits at most
    /// `wait` until the shutdown, whatever started it, has told the clients. True when it had.
    pub fn ended(&self, wait: Duration) -> bool {
        self.request();
        self.wait_told(wait)
    }
    /// True for the first request; later ones change nothing.
    fn request(&self) -> bool {
        if self.requested.set(Instant::now()).is_err() {
            return false;
        }
        // A stored permit: a shutdown asked for before the host waits for it is not lost.
        self.wake.notify_one();
        true
    }
    /// Returns once the end of the session asked for the shutdown.
    pub async fn requested(&self) {
        while self.requested.get().is_none() {
            self.wake.notified().await;
        }
    }
    /// The most the shutdown waits for `step`, which begins now.
    pub fn time_for(&self, step: Step) -> Duration {
        match self.requested.get() {
            Some(at) => step.at_session_end(at.elapsed()),
            None => step.usual(),
        }
    }
    /// The shutdown has taken every [`Step`], or its time for them ran out.
    pub fn ready(&self) {
        *self.told.lock().unwrap() = true;
        self.told_changed.notify_all();
    }
    fn wait_told(&self, wait: Duration) -> bool {
        let told = self.told.lock().unwrap();
        let (told, _) = self
            .told_changed
            .wait_timeout_while(told, wait, |told| !*told)
            .unwrap();
        *told
    }
}

/// The exit code a host leaves with instead of returning, if any: a supervised host that shut
/// down for the end of its session leaves as Windows would have ended it, so the service starts
/// the next session's host as before. Returning, its exit code 0 would stop the service.
pub fn exit_code(supervised: bool, session_ended: bool) -> Option<u32> {
    (supervised && session_ended).then_some(butterpollo_win_io::service::SESSION_ENDED_EXIT_CODE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use butterpollo_input_policy::virtual_devices_end::{BETWEEN_AT_HOST_END, VirtualDevice};
    use std::sync::Arc;

    #[tokio::test]
    async fn the_end_of_the_session_asks_for_the_shutdown_once() {
        let end = Arc::new(SessionEnd::default());
        assert!(end.request());
        assert!(!end.request());
        // The permit stored by the first request wakes the host's wait at once.
        tokio::time::timeout(Duration::from_secs(1), end.requested())
            .await
            .expect("the shutdown was asked for");
    }

    #[tokio::test]
    async fn the_host_waits_until_the_session_ends() {
        let end = Arc::new(SessionEnd::default());
        let waiting = {
            let end = end.clone();
            tokio::spawn(async move { end.requested().await })
        };
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!waiting.is_finished());
        let ending = end.clone();
        std::thread::spawn(move || ending.ended(Duration::from_millis(10)));
        tokio::time::timeout(Duration::from_secs(1), waiting)
            .await
            .expect("woken")
            .unwrap();
    }

    #[test]
    fn the_window_waits_for_shutdown_preparation_to_finish() {
        let end = Arc::new(SessionEnd::default());
        let shutdown = {
            let end = end.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(50));
                end.ready();
            })
        };
        let started = Instant::now();
        assert!(end.ended(Duration::from_secs(5)));
        assert!(started.elapsed() < Duration::from_secs(4));
        shutdown.join().unwrap();
    }

    #[test]
    fn a_shutdown_already_ready_lets_the_window_go_at_once() {
        // The service's stop came first: its shutdown finished notifying clients and releasing displays before the session ended.
        let end = SessionEnd::default();
        end.ready();
        let started = Instant::now();
        assert!(end.ended(Duration::from_secs(5)));
        assert!(started.elapsed() < Duration::from_secs(1));
        // A second end, or a second mark, changes nothing.
        end.ready();
        assert!(end.ended(Duration::from_secs(5)));
    }

    #[test]
    fn the_window_lets_windows_go_on_when_the_shutdown_takes_too_long() {
        let end = SessionEnd::default();
        let started = Instant::now();
        assert!(!end.ended(Duration::from_millis(50)));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn every_step_has_its_time_before_windows_ends_the_host() {
        let windows_ends_it = Duration::from_secs(5);
        // Each takes all it may: the next one still has what it is certain of.
        let mut gone = Duration::ZERO;
        for step in Step::ORDER {
            let most = step.at_session_end(gone);
            assert_eq!(most, step.certain(), "{step:?}");
            gone += most;
        }
        assert_eq!(gone, WAIT);
        assert!(gone + Duration::from_millis(400) < windows_ends_it);
        // What the others leave is the displays' and then the devices', to the same end.
        let quick = Duration::from_millis(60);
        let displays = Step::Displays.at_session_end(quick);
        assert!(displays > Duration::from_secs(3), "{displays:?}");
        assert_eq!(quick + displays + Step::InputDevices.certain(), WAIT);
        assert_eq!(Step::InputDevices.at_session_end(quick), WAIT - quick);
        assert_eq!(Step::InputDevices.at_session_end(WAIT * 2), Duration::ZERO);
        // All three devices one after the other, with time for the lines on the disk.
        let pauses = BETWEEN_AT_HOST_END * (VirtualDevice::ORDER.len() as u32 - 1);
        assert!(Step::InputDevices.certain() >= pauses + Duration::from_millis(200));
    }

    #[test]
    fn late_displays_get_what_the_input_devices_leave() {
        let late = WAIT - Step::InputDevices.certain();
        assert_eq!(late + Step::Displays.at_session_end(late), late);
        // No device was connected.
        let left = Step::LateDisplays.at_session_end(late);
        assert_eq!(left, Step::InputDevices.certain());
        // The devices used all of theirs.
        let devices = Step::InputDevices.at_session_end(late);
        assert_eq!(
            Step::LateDisplays.at_session_end(late + devices),
            Duration::ZERO
        );
    }

    #[test]
    fn a_session_that_ends_during_a_stop_shortens_the_steps_still_to_come() {
        let end = SessionEnd::default();
        for step in Step::ORDER {
            assert_eq!(end.time_for(step), step.usual());
        }
        assert!(end.request());
        for step in Step::ORDER {
            assert!(end.time_for(step) <= step.at_session_end(Duration::ZERO));
        }
        let before = end.time_for(Step::InputDevices);
        std::thread::sleep(Duration::from_millis(5));
        assert!(!end.request(), "a second end starts no new time");
        assert!(end.time_for(Step::InputDevices) < before);
    }

    #[test]
    fn only_a_supervised_host_ended_with_its_session_leaves_as_windows_ends_it() {
        // The code the service retries after "Windows terminated the host" (0x40010004).
        #[cfg(windows)]
        assert_eq!(exit_code(true, true), Some(1_073_807_364));
        #[cfg(target_os = "linux")]
        assert_eq!(exit_code(true, true), Some(0));
        assert_eq!(exit_code(true, false), None);
        assert_eq!(exit_code(false, true), None);
        assert_eq!(exit_code(false, false), None);
    }
}
