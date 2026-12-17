//! Answer one pinned worker's requests on a separate local channel. The
//! control thread can be waiting for Enter or a media reply, so it must
//! never be responsible for satisfying an in-flight identity check.

use super::{ChildSessions, Helper, LaunchTarget, POLL, Pipe, WorkerStamp, identity, private};
use anyhow::{Context, Result, ensure};
use butterpollo_session::workstation::supervisor::confirmation::{Identity, Server};
use std::{
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// A verifier holds a query handle to the worker. It has no reference to
/// the process job, control channel, or any of the application's resources.
pub(super) struct Console {
    stopped: Arc<Mutex<bool>>,
    thread: JoinHandle<()>,
}

impl Console {
    pub(super) fn start(pipe: Pipe, helper: &Helper) -> Result<Self> {
        ensure!(helper.target.is_worker(), "missing confirmation target");
        let target = helper.target.clone();
        let stamp = helper.stamp();
        let process = identity::WorkerProcess::pin(stamp, target.session(), target.account_sid())?;
        let stopped = Arc::new(Mutex::new(false));
        let running = stopped.clone();
        let thread = thread::Builder::new()
            .name("workstation-confirm".into())
            .spawn(move || {
                // Any failure closes the one-use server permanently. The
                // helper observes channel loss, including during startup.
                let _ = serve(pipe, target, stamp, process, &running);
            })?;
        Ok(Self { stopped, thread })
    }

    pub(super) fn running(&self) -> bool {
        !self.thread.is_finished()
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        // Only a bounded nonblocking write may hold this lock. Do not wait
        // on an OS observation. If it returns late it cannot issue a reply.
        *self.stopped.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.thread.thread().unpark();
    }
}

fn serve(
    pipe: Pipe,
    target: LaunchTarget,
    stamp: WorkerStamp,
    process: identity::WorkerProcess,
    stopped: &Mutex<bool>,
) -> Result<()> {
    let worker = target.worker.as_ref().context("missing worker logon")?;
    let pair = ChildSessions {
        parent: target.console.session,
        child: worker.session,
    };
    let active = || stopped.lock().is_ok_and(|flag| !*flag);
    let mut server = Server::default();
    let start = Instant::now();
    while active() && !pipe.connected(stamp.pid)? {
        ensure!(
            start.elapsed() < Duration::from_secs(30),
            "worker confirmation startup expired"
        );
        thread::park_timeout(POLL);
    }
    let mut recent = None::<Instant>;
    while active() {
        let Some(request) = pipe.receive_bytes()? else {
            // Avoid a tight polling loop when detached, while keeping
            // adjacent checks within a capture operation responsive.
            super::wait_for_pipe(
                if recent.is_some_and(|t| t.elapsed() < Duration::from_millis(25)) {
                    Duration::from_micros(250)
                } else {
                    POLL
                },
            );
            continue;
        };
        let response = server
            .answer(&request, || {
                private(process.recheck())?;
                private(target.check_pair(pair))?;
                private(process.recheck())?;
                Identity::new(pair, stamp, target.console.time, worker.time)
            })
            .map_err(|_| anyhow::anyhow!("workstation confirmation refused"))?;
        ensure!(pipe.connected(stamp.pid)?, "worker confirmation peer lost");
        let guard = stopped
            .lock()
            .map_err(|_| anyhow::anyhow!("worker confirmation ended"))?;
        if *guard {
            break;
        }
        pipe.send_bytes(&response)?;
        recent = Some(Instant::now());
    }
    Ok(())
}
