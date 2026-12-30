//! A lease check borrows neither the display nor the host's session while
//! Windows answers. Only the matching lease may consume the result.
use super::*;
use std::sync::{Arc, LazyLock, mpsc};

pub struct Renewal {
    previous: Arc<Control>,
    generation: u64,
    replacement: Option<Control>,
    exists: Result<bool>,
}

/// Bound the heartbeat separately from a subsequent PnP repair. A driver
/// stuck even in DeviceIoControl or log drain costs at most one worker.
pub(super) fn renew(driver: Arc<Control>, id: u64) -> Result<()> {
    type Request = (Arc<Control>, u64, mpsc::SyncSender<Result<()>>);
    static WORKER: LazyLock<std::io::Result<mpsc::SyncSender<Request>>> = LazyLock::new(|| {
        let (send, requests) = mpsc::sync_channel::<Request>(8);
        std::thread::Builder::new()
            .name("display-renew".into())
            .spawn(move || {
                for (driver, id, reply) in requests {
                    let _ = reply.send(driver.renew(id));
                }
            })?;
        Ok(send)
    });
    let (reply, result) = mpsc::sync_channel(0);
    WORKER
        .as_ref()
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .try_send((driver, id, reply))
        .map_err(|_| anyhow::anyhow!("display renewal is busy"))?;
    result
        .recv_timeout(Duration::from_secs(1))
        .context("display lease renewal timed out")?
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
    pub(in crate::display) fn check_lease(
        &self,
        recover: bool,
    ) -> impl FnOnce() -> Result<Renewal> + use<> {
        let (previous, generation, id) = (self.driver.clone(), self.generation, self.id);
        move || {
            let exists = lease_exists(renew(previous.clone(), id));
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
                    super::super::super::driver_probe::wait_for_open(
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
