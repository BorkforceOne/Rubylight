//! Own the desktop on a dedicated thread, independently of any stream.
//!
//! The Windows control is apartment-bound. All calls, including destruction,
//! must run on its message-pump thread. The coordinator holds only a channel.
//! Losing that channel releases the control but never authorizes sign-out.

use super::{
    child::{ChildDesktop, ChildSessions},
    provider::ProviderError,
    supervisor::{RefusalReason, RefusalStep},
};
use std::{
    sync::{
        Arc,
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, ProviderError>;

/// Created, used and dropped on the same thread. No Send bound on the owner.
/// A failed open still receives finish on explicit startup rollback. It must
/// distinguish an unstarted control from one that may have created a child.
pub trait DesktopOwner {
    /// Check the deadline again immediately before requesting a new
    /// desktop. Slow preflight must not start a sign-in after cancellation.
    fn open(&mut self, deadline: Instant) -> Result<ChildSessions>;
    fn pump(&mut self) -> Result<()>;
    fn verify(&mut self) -> Result<ChildSessions>;
    /// Recheck sign-out authority locally, including the original logon.
    fn finish(&mut self) -> Result<()>;
    /// Whether the failed `finish` may be tried once more: Windows was not asked to sign
    /// anybody out yet, and all that was proven about the session still stands.
    fn may_finish_again(&self) -> bool {
        false
    }
}

const PUMP_INTERVAL: Duration = Duration::from_millis(25);
/// How long an End looks again when Windows gives no answer, before it lets go of the desktop.
pub const LOOK_AGAIN: Duration = Duration::from_secs(1);
const HEARTBEAT: Duration = Duration::from_millis(500);
const VERIFY_TIMEOUT: Duration = Duration::from_secs(3);
const DROP_JOIN_TIMEOUT: Duration = Duration::from_secs(2);

enum Command {
    Verify(SyncSender<Result<ChildSessions>>),
    Finish,
}

enum Ended {
    /// The thread is over, and with it every proof that this session is ours.
    Over(Result<()>),
    /// This try failed. The owner still holds the session and takes another one.
    Again(ProviderError),
}

struct Running {
    generation: u64,
    commands: Option<SyncSender<Command>>,
    finished: Receiver<Ended>,
    ending: bool,
    fenced: bool,
    failed: Option<ProviderError>,
}

/// At most one thread may own a generation. A timeout fences the caller
/// without forgetting the pending cleanup or posting a second sign-out.
/// Only an owner that says so is asked again after a try that failed.
pub struct RetainedDesktop {
    factory: Arc<dyn Fn() -> Box<dyn DesktopOwner> + Send + Sync>,
    open_timeout: Duration,
    end_timeout: Duration,
    running: Option<Running>,
    last_generation: u64,
}

impl RetainedDesktop {
    pub fn new(
        factory: impl Fn() -> Box<dyn DesktopOwner> + Send + Sync + 'static,
        open_timeout: Duration,
        end_timeout: Duration,
    ) -> Self {
        Self {
            factory: Arc::new(factory),
            open_timeout,
            end_timeout,
            running: None,
            last_generation: 0,
        }
    }
}

impl Drop for RetainedDesktop {
    fn drop(&mut self) {
        // Release the command channel WITHOUT sending Finish or signing out
        // (Workstation Mode invariant: losing the owner channel never
        // authorizes sign-out), then wait boundedly for the STA thread to
        // finish dropping its control and COM apartment.
        if let Some(mut running) = self.running.take() {
            running.commands.take();
            while let Ok(Ended::Again(_)) = running.finished.recv_timeout(DROP_JOIN_TIMEOUT) {}
        }
    }
}

fn drive(
    mut owner: Box<dyn DesktopOwner>,
    commands: Receiver<Command>,
    opened: SyncSender<Result<ChildSessions>>,
    ended: &SyncSender<Ended>,
    deadline: Instant,
) -> Result<()> {
    let pair = if Instant::now() >= deadline {
        Err(ProviderError::Unavailable)
    } else {
        owner.open(deadline)
    }
    .and_then(|pair| {
        pair.validate()?;
        Ok(pair)
    });
    let _ = opened.send(pair.clone());
    let verify = |owner: &mut dyn DesktopOwner| {
        let fresh = owner.verify()?;
        if pair.as_ref() != Ok(&fresh) {
            return Err(ProviderError::Unavailable);
        }
        Ok(fresh)
    };
    let mut last = Instant::now();
    // From the first try to sign out the owner is disconnected, and only `finish` checks it.
    let mut ending = false;
    loop {
        if pair.is_ok() {
            // A missed heartbeat is never repaired by finding an apparently
            // identical session later. Drop only the local connection.
            owner.pump()?;
            if !ending && last.elapsed() >= HEARTBEAT {
                verify(owner.as_mut())?;
                last = Instant::now();
            }
        }
        match commands.recv_timeout(PUMP_INTERVAL) {
            Ok(Command::Verify(reply)) => {
                let fresh = verify(owner.as_mut());
                let _ = reply.send(fresh.clone());
                fresh?;
                last = Instant::now();
            }
            Ok(Command::Finish) => {
                if pair.is_ok() && !ending {
                    // Everything is still connected, so an answer that is missing can come yet.
                    // Another session is an answer, and final.
                    let until = Instant::now() + LOOK_AGAIN;
                    let fresh = loop {
                        match owner.verify() {
                            Err(_) if Instant::now() < until => thread::sleep(PUMP_INTERVAL),
                            answer => break answer?,
                        }
                    };
                    if pair.as_ref() != Ok(&fresh) {
                        return Err(ProviderError::Unavailable);
                    }
                }
                match owner.finish() {
                    Err(error) if owner.may_finish_again() => {
                        ending = true;
                        let _ = ended.send(Ended::Again(error));
                    }
                    done => return done,
                }
            }
            Err(RecvTimeoutError::Disconnected) => return Err(ProviderError::Unavailable),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

impl ChildDesktop for RetainedDesktop {
    fn connect(&mut self, generation: u64) -> Result<ChildSessions> {
        if self.running.is_some() || generation <= self.last_generation {
            return Err(ProviderError::Unavailable);
        }
        self.last_generation = generation;
        let (commands, requests) = mpsc::sync_channel(2);
        let (ready, opened) = mpsc::sync_channel(1);
        // One failed try that nobody waited for, and the end of the thread.
        let (done, finished) = mpsc::sync_channel(2);
        let factory = Arc::clone(&self.factory);
        let deadline = Instant::now()
            .checked_add(self.open_timeout)
            .ok_or(ProviderError::Unavailable)?;
        thread::Builder::new()
            .name("workstation-desktop".into())
            .spawn(move || {
                let result = drive(factory(), requests, ready, &done, deadline);
                // drive has already dropped the control and COM apartment.
                let _ = done.send(Ended::Over(result));
            })
            .map_err(|_| ProviderError::Unavailable)?;
        let running = self.running.insert(Running {
            generation,
            commands: Some(commands),
            finished,
            ending: false,
            fenced: true,
            failed: None,
        });
        opened
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|error| {
                RefusalReason::OwnerControl
                    .at(match error {
                        RecvTimeoutError::Timeout => RefusalStep::OpenTimeout,
                        RecvTimeoutError::Disconnected => RefusalStep::DesktopThread,
                    })
                    .into_error()
            })??;
        running.fenced = false;
        self.recheck(generation).map_err(|error| {
            // The desktop thread can end between opening and this check. Say
            // why it ended. The same failure still refuses every later call.
            let Some(running) = self.running.as_mut() else {
                return error;
            };
            running.fenced = true;
            if error == ProviderError::Unavailable
                && let Ok(Ended::Over(Err(cause))) =
                    running.finished.recv_timeout(DROP_JOIN_TIMEOUT)
            {
                running.failed = Some(cause.clone());
                return cause;
            }
            error
        })
    }

    fn recheck(&mut self, generation: u64) -> Result<ChildSessions> {
        let running = self
            .running
            .as_mut()
            .filter(|r| r.generation == generation && !r.fenced)
            .ok_or(ProviderError::Unavailable)?;
        let (reply, result) = mpsc::sync_channel(1);
        running.fenced = true;
        running
            .commands
            .as_ref()
            .ok_or(ProviderError::Unavailable)?
            .try_send(Command::Verify(reply))
            .map_err(|_| ProviderError::Unavailable)?;
        let pair = result
            .recv_timeout(VERIFY_TIMEOUT)
            .map_err(|_| ProviderError::Unavailable)??;
        running.fenced = false;
        Ok(pair)
    }

    fn pinned_worker(&self, _: u64) -> Result<Option<super::SessionEvidence>> {
        // This type only hosts the connection on the local STA.
        Ok(None)
    }

    fn end(&mut self, generation: u64) -> Result<()> {
        if generation == 0 || generation != self.last_generation {
            return Err(ProviderError::Unavailable);
        }
        let Some(running) = self.running.as_mut() else {
            return Ok(());
        };
        running.fenced = true;
        if let Some(error) = &running.failed {
            return Err(error.clone());
        }
        if !running.ending {
            // Only a single verification can be outstanding, so the second
            // slot is always reserved for cleanup, including during timeout.
            if let Some(commands) = &running.commands {
                let _ = commands.try_send(Command::Finish);
            }
            running.ending = true;
        }
        match running.finished.recv_timeout(self.end_timeout) {
            Ok(Ended::Over(Ok(()))) => {
                self.running = None;
                Ok(())
            }
            Ok(Ended::Again(error)) => {
                running.ending = false;
                Err(error)
            }
            Err(RecvTimeoutError::Timeout) => Err(ProviderError::failed("desktop cleanup pending")),
            Ok(Ended::Over(Err(error))) => {
                running.failed = Some(error.clone());
                Err(error)
            }
            Err(RecvTimeoutError::Disconnected) => {
                running.failed = Some(ProviderError::Unavailable);
                Err(ProviderError::Unavailable)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        rc::Rc,
        sync::{
            Mutex,
            atomic::{AtomicBool, AtomicU32, Ordering::SeqCst},
        },
    };

    const PAIR: ChildSessions = ChildSessions {
        parent: 3,
        child: 7,
    };
    const WAIT: Duration = Duration::from_secs(3);

    #[derive(Default)]
    struct Observations {
        opens: AtomicU32,
        verifies: AtomicU32,
        pumps: AtomicU32,
        ends: AtomicU32,
        fail_open: AtomicBool,
        replacement: AtomicBool,
        fail_pump: AtomicBool,
        /// How many looks at the session get no answer.
        misses: AtomicU32,
        /// How many tries to sign out fail before Windows is asked.
        slow_ends: AtomicU32,
        /// The next one fails for good.
        drift: AtomicBool,
        stall: Mutex<Option<Receiver<()>>>,
    }

    struct Local {
        // The real STA cannot be sent to a different thread either.
        thread: Rc<thread::ThreadId>,
        seen: Arc<Observations>,
        dropped: mpsc::Sender<()>,
        again: bool,
    }

    impl Local {
        fn on_thread(&self) {
            assert_eq!(*self.thread, thread::current().id());
        }
    }

    impl DesktopOwner for Local {
        fn open(&mut self, _: Instant) -> Result<ChildSessions> {
            self.on_thread();
            self.seen.opens.fetch_add(1, SeqCst);
            if self.seen.fail_open.load(SeqCst) {
                return Err(ProviderError::Unavailable);
            }
            Ok(PAIR)
        }
        fn pump(&mut self) -> Result<()> {
            self.on_thread();
            self.seen.pumps.fetch_add(1, SeqCst);
            if self.seen.fail_pump.load(SeqCst) {
                return Err(RefusalReason::OwnerControl
                    .at(RefusalStep::ConnectionLost)
                    .into_error());
            }
            Ok(())
        }
        fn verify(&mut self) -> Result<ChildSessions> {
            self.on_thread();
            self.seen.verifies.fetch_add(1, SeqCst);
            let misses = self.seen.misses.load(SeqCst);
            if misses > 0 {
                self.seen.misses.store(misses - 1, SeqCst);
                return Err(ProviderError::failed("no answer"));
            }
            if self.seen.replacement.load(SeqCst) {
                return Ok(ChildSessions { child: 8, ..PAIR });
            }
            Ok(PAIR)
        }
        fn finish(&mut self) -> Result<()> {
            self.on_thread();
            self.seen.ends.fetch_add(1, SeqCst);
            if let Some(wait) = self.seen.stall.lock().unwrap().take() {
                wait.recv_timeout(WAIT).unwrap();
            }
            let slow = &self.seen.slow_ends;
            self.again = slow.load(SeqCst) > 0;
            if self.again {
                slow.fetch_sub(1, SeqCst);
                // Disconnected by now, so a heartbeat would find something else.
                self.seen.replacement.store(true, SeqCst);
                return Err(ProviderError::failed("Windows was slow"));
            }
            if self.seen.drift.load(SeqCst) {
                return Err(ProviderError::failed("another session"));
            }
            Ok(())
        }
        fn may_finish_again(&self) -> bool {
            self.again
        }
    }

    impl Drop for Local {
        fn drop(&mut self) {
            self.on_thread();
            let _ = self.dropped.send(());
        }
    }

    fn fixture() -> (RetainedDesktop, Arc<Observations>, Receiver<()>) {
        let caller = thread::current().id();
        let seen = Arc::new(Observations::default());
        let observer = seen.clone();
        let (dropped, finished) = mpsc::channel();
        let desktop = RetainedDesktop::new(
            move || {
                assert_ne!(thread::current().id(), caller);
                Box::new(Local {
                    thread: Rc::new(thread::current().id()),
                    seen: observer.clone(),
                    dropped: dropped.clone(),
                    again: false,
                })
            },
            WAIT,
            WAIT,
        );
        (desktop, seen, finished)
    }

    #[test]
    fn one_sta_across_rechecks_and_only_explicit_end_signs_out() {
        let (mut owner, seen, dropped) = fixture();
        assert!(owner.connect(0).is_err());
        assert_eq!(owner.connect(3), Ok(PAIR));
        assert!(owner.connect(4).is_err());
        assert!(owner.recheck(4).is_err());
        assert!(owner.end(2).is_err());
        assert_eq!(owner.recheck(3), Ok(PAIR));
        assert_eq!(seen.opens.load(SeqCst), 1);
        assert!(seen.verifies.load(SeqCst) >= 2 && seen.pumps.load(SeqCst) >= 2);
        assert_eq!(seen.ends.load(SeqCst), 0);
        owner.end(3).unwrap();
        dropped.try_recv().unwrap();
        owner.end(3).unwrap();
        assert!(owner.connect(3).is_err());
        assert_eq!(owner.connect(4), Ok(PAIR));
        assert!(owner.end(3).is_err());
        drop(owner);
        dropped.recv_timeout(WAIT).unwrap();
        assert_eq!(seen.ends.load(SeqCst), 1);
    }

    #[test]
    fn a_desktop_lost_right_after_opening_reports_why_and_stays_refused() {
        let (mut owner, seen, dropped) = fixture();
        seen.fail_pump.store(true, SeqCst);
        let lost = Err(RefusalReason::OwnerControl
            .at(RefusalStep::ConnectionLost)
            .into_error());
        assert_eq!(owner.connect(1), lost);
        dropped.recv_timeout(WAIT).unwrap();
        assert!(owner.recheck(1).is_err());
        assert_eq!(owner.end(1), lost.map(|_| ()));
        assert!(owner.connect(2).is_err());
        assert_eq!(seen.ends.load(SeqCst), 0);
    }

    #[test]
    fn detached_owner_keeps_pumping_without_consumer_or_cleanup_request() {
        let (mut owner, seen, dropped) = fixture();
        owner.connect(1).unwrap();
        seen.fail_pump.store(true, SeqCst);
        dropped.recv_timeout(WAIT).unwrap();
        assert!(owner.recheck(1).is_err());
        assert!(owner.end(1).is_err());
        assert!(owner.connect(2).is_err());
        assert_eq!(seen.ends.load(SeqCst), 0);
    }

    #[test]
    fn detached_heartbeat_detects_replacement_without_another_request() {
        let (mut owner, seen, dropped) = fixture();
        owner.connect(12).unwrap();
        seen.replacement.store(true, SeqCst);
        dropped.recv_timeout(WAIT).unwrap();
        seen.replacement.store(false, SeqCst);
        assert!(owner.recheck(12).is_err());
        assert!(owner.end(12).is_err());
        assert!(owner.end(12).is_err());
        assert_eq!(seen.ends.load(SeqCst), 0);
    }

    #[test]
    fn expired_attempt_cannot_start_a_late_windows_sign_in() {
        let (mut owner, seen, dropped) = fixture();
        owner.open_timeout = Duration::ZERO;
        assert!(owner.connect(1).is_err());
        assert!(owner.recheck(1).is_err());
        owner.end(1).unwrap();
        dropped.try_recv().unwrap();
        assert_eq!(seen.opens.load(SeqCst), 0);
        assert_eq!(seen.verifies.load(SeqCst), 0);
    }

    #[test]
    fn a_crashed_desktop_thread_is_not_reported_as_a_timeout() {
        let mut owner = RetainedDesktop::new(|| panic!("test: the desktop crashes"), WAIT, WAIT);
        let started = Instant::now();
        assert_eq!(
            owner.connect(1),
            Err(RefusalReason::OwnerControl
                .at(RefusalStep::DesktopThread)
                .into_error())
        );
        assert!(started.elapsed() < WAIT);
        assert!(owner.connect(2).is_err());
    }

    #[test]
    fn failed_open_can_only_roll_back_its_own_attempt() {
        let (mut owner, seen, dropped) = fixture();
        seen.fail_open.store(true, SeqCst);
        assert!(owner.connect(1).is_err());
        assert!(owner.recheck(1).is_err());
        assert!(owner.end(2).is_err());
        assert!(owner.connect(2).is_err());
        owner.end(1).unwrap();
        dropped.try_recv().unwrap();
        seen.fail_open.store(false, SeqCst);
        assert_eq!(owner.connect(2), Ok(PAIR));
        owner.end(2).unwrap();
        assert_eq!(seen.ends.load(SeqCst), 2);
    }

    #[test]
    fn drop_releases_channel_and_waits_for_sta_without_signing_out() {
        let (mut owner, seen, dropped) = fixture();
        owner.connect(99).unwrap();
        // Dropping RetainedDesktop must drop the command channel so the STA
        // exits cleanly and drops Local before Drop returns, without calling
        // finish() (sign-out requires explicit end()).
        drop(owner);
        dropped.try_recv().unwrap();
        assert_eq!(seen.ends.load(SeqCst), 0);
    }

    #[test]
    fn delayed_finish_cannot_queue_a_second_signout_or_admit_a_replacement() {
        let (mut owner, seen, _) = fixture();
        let (resume, wait) = mpsc::channel();
        *seen.stall.lock().unwrap() = Some(wait);
        owner.connect(1).unwrap();
        owner.end_timeout = Duration::ZERO;
        assert!(owner.end(1).is_err());
        assert!(owner.end(1).is_err());
        assert!(owner.recheck(1).is_err());
        assert!(owner.connect(2).is_err());
        resume.send(()).unwrap();
        owner.end_timeout = WAIT;
        owner.end(1).unwrap();
        assert_eq!(seen.ends.load(SeqCst), 1);
    }

    #[test]
    fn a_sign_out_that_windows_was_too_slow_for_can_be_asked_for_again() {
        let (mut owner, seen, dropped) = fixture();
        owner.connect(1).unwrap();
        seen.slow_ends.store(2, SeqCst);
        for tries in 1..=2 {
            assert_eq!(owner.end(1), Err(ProviderError::failed("Windows was slow")));
            assert_eq!(seen.ends.load(SeqCst), tries);
            assert!(owner.recheck(1).is_err() && owner.connect(2).is_err());
            // Longer than a heartbeat: the owner waits for the next try and asks nothing itself.
            thread::sleep(HEARTBEAT + PUMP_INTERVAL * 4);
            assert_eq!(seen.ends.load(SeqCst), tries);
            assert!(dropped.try_recv().is_err());
        }
        owner.end(1).unwrap();
        assert_eq!(seen.ends.load(SeqCst), 3);
        dropped.try_recv().unwrap();
    }

    #[test]
    fn an_answer_that_is_missing_when_an_end_begins_is_waited_for_a_moment() {
        let (mut owner, seen, _) = fixture();
        owner.connect(1).unwrap();
        seen.misses.store(3, SeqCst);
        owner.end(1).unwrap();
        assert_eq!(seen.ends.load(SeqCst), 1);

        // One that never comes, and another session, still sign nobody out.
        for (misses, error) in [
            (u32::MAX, ProviderError::failed("no answer")),
            (0, ProviderError::Unavailable),
        ] {
            let (mut owner, seen, dropped) = fixture();
            owner.connect(1).unwrap();
            seen.misses.store(misses, SeqCst);
            seen.replacement.store(true, SeqCst);
            assert_eq!(owner.end(1), Err(error));
            assert_eq!(seen.ends.load(SeqCst), 0);
            dropped.try_recv().unwrap();
        }
    }

    #[test]
    fn a_session_that_changed_after_a_slow_try_is_never_asked_for_again() {
        let (mut owner, seen, dropped) = fixture();
        owner.connect(1).unwrap();
        seen.slow_ends.store(1, SeqCst);
        seen.drift.store(true, SeqCst);
        assert!(owner.end(1).is_err());
        for _ in 0..3 {
            assert_eq!(owner.end(1), Err(ProviderError::failed("another session")));
        }
        dropped.try_recv().unwrap();
        assert_eq!(seen.ends.load(SeqCst), 2);
    }

    #[test]
    fn a_failed_try_that_nobody_waited_for_is_told_before_the_next_one() {
        let (mut owner, seen, dropped) = fixture();
        owner.connect(1).unwrap();
        seen.slow_ends.store(1, SeqCst);
        let (resume, wait) = mpsc::channel();
        *seen.stall.lock().unwrap() = Some(wait);
        owner.end_timeout = Duration::ZERO;
        assert_eq!(
            owner.end(1),
            Err(ProviderError::failed("desktop cleanup pending"))
        );
        resume.send(()).unwrap();
        owner.end_timeout = WAIT;
        assert_eq!(owner.end(1), Err(ProviderError::failed("Windows was slow")));
        assert_eq!(seen.ends.load(SeqCst), 1);
        // Dropped in the middle of it, it signs nobody out.
        drop(owner);
        dropped.try_recv().unwrap();
        assert_eq!(seen.ends.load(SeqCst), 1);
    }
}
