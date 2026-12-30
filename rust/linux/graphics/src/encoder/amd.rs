//! Keep startup checks off the AMD video engine while a stream uses it.
//! A check owns its place through the native encoder's destructor, even if
//! the host stopped waiting for that worker. Streams can run together.
use anyhow::{Result, ensure};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Users {
    checking: bool,
    waiting: usize,
    streaming: usize,
}

#[derive(Default)]
struct Gate {
    users: Mutex<Users>,
    closed: Condvar,
}

pub(super) struct Lease<'a> {
    gate: &'a Gate,
    check: bool,
    pub(super) recording: Option<std::sync::Arc<super::interrupted::Recording>>,
}

impl Lease<'_> {
    pub(super) fn record(
        &mut self,
        stage: &str,
        settings: &rubylight_linux_encode::Settings,
    ) -> Result<()> {
        self.recording = super::interrupted::begin(stage, settings)?;
        Ok(())
    }
}

/// Fields drop in order. Even on a worker that failed to start, close
/// the codec and its device before admitting the next session.
pub(super) struct Active<'a, T> {
    pub encoder: T,
    pub lease: Option<Lease<'a>>,
}

impl Gate {
    fn enter(&self, check: bool, limit: Duration) -> Result<Lease<'_>> {
        let mut users = self.users.lock().unwrap_or_else(|e| e.into_inner());
        if check {
            ensure!(
                !users.checking && users.waiting == 0 && users.streaming == 0,
                "the AMD encoder check yielded to another session"
            );
            users.checking = true;
        } else {
            users.waiting += 1;
            (users, _) = self
                .closed
                .wait_timeout_while(users, limit, |u| u.checking)
                .unwrap_or_else(|e| e.into_inner());
            users.waiting -= 1;
            ensure!(
                !users.checking,
                "the AMD encoder check has not finished closing"
            );
            users.streaming += 1;
        }
        Ok(Lease {
            gate: self,
            check,
            recording: None,
        })
    }
}

impl Drop for Lease<'_> {
    fn drop(&mut self) {
        let mut users = self.gate.users.lock().unwrap_or_else(|e| e.into_inner());
        if self.check {
            users.checking = false;
            self.gate.closed.notify_all();
        } else {
            users.streaming -= 1;
        }
    }
}

pub(super) fn enter(backend: &str, check: bool) -> Result<Option<Lease<'static>>> {
    static GATE: std::sync::LazyLock<Gate> = std::sync::LazyLock::new(Gate::default);
    if backend != "amf" {
        return Ok(None);
    }
    let lease = GATE.enter(check, Duration::from_secs(2))?;
    // The device can have failed while the launch waited for the check.
    crate::device_loss::DeviceLost::check()?;
    Ok(Some(lease))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_leave_no_picture_or_device_in_the_next_stream() {
        struct Fake<'a>(&'a Gate, &'a Mutex<Vec<&'static str>>);
        impl Drop for Fake<'_> {
            fn drop(&mut self) {
                for step in ["drain", "close codec", "close device"] {
                    self.1.lock().unwrap().push(step);
                    assert!(self.0.enter(false, Duration::ZERO).is_err());
                }
            }
        }
        let gate = Gate::default();
        for size in [(320, 240), (640, 480), (1920, 1080)] {
            let lease = gate.enter(true, Duration::ZERO).unwrap();
            let log = Mutex::new(vec!["submit"]);
            let (release, stalled) = std::sync::mpsc::channel();
            std::thread::scope(|scope| {
                let log = &log;
                let check = Active {
                    encoder: Fake(&gate, log),
                    lease: Some(lease),
                };
                scope.spawn(move || {
                    stalled.recv().unwrap();
                    drop(check);
                });
                assert!(gate.enter(false, Duration::ZERO).is_err(), "{size:?}");
                release.send(()).unwrap();
                let _stream = gate.enter(false, Duration::from_secs(2)).unwrap();
                log.lock().unwrap().push("stream");
                let _second = gate.enter(false, Duration::ZERO).unwrap();
                assert!(gate.enter(true, Duration::ZERO).is_err());
            });
            assert_eq!(
                log.into_inner().unwrap(),
                ["submit", "drain", "close codec", "close device", "stream"]
            );
        }
    }
}
