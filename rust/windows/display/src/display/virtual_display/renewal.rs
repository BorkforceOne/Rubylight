//! A lease check borrows neither the display nor the host's session while
//! Windows answers. Only the matching lease may consume the result.
use super::*;
#[cfg(test)]
use std::sync::mpsc;
use std::sync::{
    Arc, Condvar, Mutex, Weak,
    atomic::{AtomicU32, Ordering},
};

pub struct Renewal {
    previous: Arc<Control>,
    generation: u64,
    replacement: Option<Control>,
    exists: Result<bool>,
}

// Each control generation owns one slot, with no queue. A timed-out call
// remains the only one for that handle until the native operation returns.
pub(super) type Slot = Arc<Mutex<Weak<Flight>>>;
pub(super) struct Flight {
    deadline: Instant,
    answer: Mutex<Option<Result<bool, String>>>,
    done: Condvar,
}

struct Permit;
static RUNNING: AtomicU32 = AtomicU32::new(0);
impl Drop for Permit {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::Relaxed);
    }
}

fn renew(
    owner: Weak<Mutex<Weak<Flight>>>,
    drain: impl FnOnce() + Send + 'static,
    beat: impl FnOnce() -> Result<bool> + Send + 'static,
) -> Result<Result<bool>> {
    let flight = {
        let slot = owner.upgrade().context("display lease released")?;
        let mut current = slot.lock().unwrap();
        if let Some(active) = current.upgrade() {
            active
        } else {
            // Reserve room for a replacement generation of every monitor.
            const LIMIT: u32 = 2 * rubylight_vdisplay_proto::modes::MAX_MONITORS;
            let count = RUNNING.fetch_add(1, Ordering::Relaxed);
            let permit = Permit;
            anyhow::ensure!(count < LIMIT, "too many stalled display renewals");
            let flight = Arc::new(Flight {
                deadline: Instant::now() + Duration::from_secs(1),
                answer: Mutex::new(None),
                done: Condvar::new(),
            });
            let work = flight.clone();
            std::thread::Builder::new()
                .name("display-renew".into())
                .spawn(move || {
                    let _permit = permit;
                    let live = || owner.strong_count() != 0 && Instant::now() < work.deadline;
                    if live() {
                        drain();
                    }
                    // A blocked log read can outlive both its deadline and monitor.
                    let answer = if live() {
                        beat().map_err(|e| format!("{e:#}"))
                    } else {
                        Err("expired display renewal".into())
                    };
                    *work.answer.lock().unwrap() = Some(answer);
                    work.done.notify_all();
                })?;
            *current = Arc::downgrade(&flight);
            flight
        }
    };
    let (answer, _) = flight
        .done
        .wait_timeout_while(
            flight.answer.lock().unwrap(),
            flight.deadline.saturating_duration_since(Instant::now()),
            |a| a.is_none(),
        )
        .unwrap();
    Ok(answer
        .clone()
        .context("display lease renewal timed out")?
        .map_err(anyhow::Error::msg))
}

fn replacement<T>(
    exists: &Result<bool>,
    recover: bool,
    open: impl FnOnce() -> Result<T>,
) -> Result<Option<T>> {
    match exists {
        Ok(false) if recover => open().map(Some),
        // Reopen for the next heartbeat, never treat a transport failure
        // as permission to add a second monitor.
        Err(_) => Ok(open().ok()),
        _ => Ok(None),
    }
}

impl VirtualDisplay {
    pub(super) fn renew_control(&self) -> impl FnOnce() -> Result<Result<bool>> + use<> {
        let owner = Arc::downgrade(&self.renewals);
        let (log, driver, id) = (self.driver.clone(), self.driver.clone(), self.id);
        move || {
            renew(
                owner,
                move || log.drain_log(),
                move || lease_exists(driver.heartbeat(id)),
            )
        }
    }

    pub(in crate::display) fn check_lease(
        &self,
        recover: bool,
    ) -> impl FnOnce() -> Result<Renewal> + use<> {
        let renew = self.renew_control();
        let (previous, generation) = (self.driver.clone(), self.generation);
        move || {
            let exists = renew()?;
            let replacement = replacement(
                &exists,
                recover,
                super::super::driver_probe::open_for_create,
            )?;
            Ok(Renewal {
                previous,
                generation,
                replacement,
                exists,
            })
        }
    }

    fn matches_check(&self, check: &Renewal) -> bool {
        self.generation == check.generation && Arc::ptr_eq(&self.driver, &check.previous)
    }

    pub(in crate::display) fn warm_renewed(&mut self, check: &Renewal) -> bool {
        if self.matches_check(check) && matches!(check.exists, Ok(true)) {
            self.last_feed = Instant::now();
            self.last_renew = self.last_feed;
            true
        } else {
            false
        }
    }

    pub(super) fn accept(&mut self, check: Renewal) -> Result<bool> {
        anyhow::ensure!(
            self.matches_check(&check),
            "display lease changed during renewal"
        );
        self.last_renew = Instant::now();
        if let Some(driver) = check.replacement {
            self.renewals = Slot::default();
            self.driver = Arc::new(driver);
        }
        check.exists
    }
}

#[test]
fn blocked_reopen_never_owns_the_display_and_cannot_authorize_creation() {
    use std::sync::{Mutex, OnceLock};
    for exists in [Ok(false), Err(anyhow::anyhow!("transport failed"))] {
        let state = Mutex::new(Some(exists));
        let (blocked, reply) = mpsc::channel::<Result<()>>();
        let (started, ready) = mpsc::channel();
        std::thread::scope(|scope| {
            let check = state.lock().unwrap().take().unwrap();
            let resume = scope.spawn(move || {
                let opened = replacement(&check, true, || {
                    started.send(()).unwrap();
                    super::super::driver_probe::wait_for_open(
                        reply,
                        &OnceLock::new(),
                        Duration::from_millis(100),
                    )
                });
                match check {
                    Ok(false) => assert!(opened.is_err()),
                    Err(_) => assert!(opened.unwrap().is_none()),
                    _ => unreachable!(),
                }
            });
            ready.recv().unwrap();
            assert!(state.try_lock().is_ok());
            resume.join().unwrap();
            assert!(blocked.send(Ok(())).is_err());
        });
    }
}

#[test]
fn blocked_lease_does_not_delay_another_or_send_a_late_heartbeat() {
    let a = Slot::default();
    let b = Slot::default();
    let (release, blocked) = mpsc::channel();
    let (beat, late) = mpsc::channel();
    assert!(
        renew(
            Arc::downgrade(&a),
            move || blocked.recv().unwrap(),
            move || {
                beat.send(()).unwrap();
                Ok(true)
            }
        )
        .is_err()
    );
    // Retry shares A's expired flight, with no deferred work.
    assert!(renew(Arc::downgrade(&a), || panic!("duplicate"), || Ok(true)).is_err());
    assert!(
        renew(Arc::downgrade(&b), || {}, || Ok(true))
            .unwrap()
            .unwrap()
    );
    let old = Arc::downgrade(&a);
    drop(a);
    release.send(()).unwrap();
    assert_eq!(
        late.recv_timeout(Duration::from_secs(2)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
    assert!(renew(old, || panic!("released"), || Ok(true)).is_err());
}
