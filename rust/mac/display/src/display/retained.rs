//! A remote monitor keeps its display across streams and repairs a lost output.

use super::{Guard, Monitor, VirtualOptions};
use crate::lock;
use anyhow::Result;
use butterpollo_media_policy::framegen::Rate;
use std::{
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

pub struct Retained {
    pub output: String,
    pub mode: (u32, u32, u32, bool),
    guard: Option<Arc<Mutex<Guard>>>,
    _stop: Option<mpsc::Sender<()>>,
}

impl Retained {
    // A retained macOS display needs the same idle-sleep assertion while waiting for a stream.
    pub fn stream_started(&self) {}

    pub fn stream_stopped(&self) {}

    pub fn capture_target(&self) -> (String, u64) {
        self.guard.as_ref().map_or_else(
            || (self.output.clone(), 0),
            |guard| {
                let guard = lock(guard);
                (guard.output.clone(), guard.generation())
            },
        )
    }

    pub fn switch_hdr(&self, requested: Option<bool>) -> Result<bool> {
        self.guard
            .as_ref()
            .map_or(Ok(false), |guard| lock(guard).switch_hdr(requested))
    }

    pub fn current_output(&self) -> String {
        self.capture_target().0
    }

    pub fn owns_monitor(&self, monitor: &Monitor) -> bool {
        self.guard
            .as_ref()
            .is_some_and(|guard| lock(guard).owns(monitor))
    }

    /// A lease with no display behind it, for host tests.
    pub fn inert(output: &str) -> Self {
        Self {
            output: output.to_owned(),
            mode: (0, 0, 0, false),
            guard: None,
            _stop: None,
        }
    }

    pub fn create(id: &str, width: u32, height: u32, fps: u32, hdr: bool) -> Result<Self> {
        Self::create_rate(id, width, height, Rate(fps.saturating_mul(1000)), hdr)
    }

    pub fn create_rate(id: &str, width: u32, height: u32, rate: Rate, hdr: bool) -> Result<Self> {
        Self::create_options(
            id,
            width,
            height,
            rate,
            hdr,
            &VirtualOptions::default(),
            None,
        )
    }

    pub fn create_options(
        id: &str,
        width: u32,
        height: u32,
        rate: Rate,
        hdr: bool,
        options: &VirtualOptions,
        on_recovery: Option<Box<dyn Fn() -> Result<()> + Send>>,
    ) -> Result<Self> {
        let guard = Guard::new_virtual_options(
            "",
            true,
            id,
            width,
            height,
            rate,
            Some(hdr),
            None,
            None,
            options,
        )?;
        let output = guard.output.clone();
        let (width, height, rate) = guard
            .virtual_current_mode()
            .unwrap_or((width, height, rate.0));
        let guard = Arc::new(Mutex::new(guard));
        let worker_guard = Arc::downgrade(&guard);
        let (stop, stopped) = mpsc::channel();
        std::thread::Builder::new()
            .name("mac-remote-monitor".into())
            .spawn(move || {
                while matches!(
                    stopped.recv_timeout(Duration::from_secs(1)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    let Some(guard) = worker_guard.upgrade() else {
                        break;
                    };
                    let recovered = lock(&guard).feed();
                    drop(guard);
                    if !matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                        break;
                    }
                    let result = match recovered {
                        Ok(true) => on_recovery.as_ref().map_or(Ok(()), |recover| recover()),
                        Ok(false) => Ok(()),
                        Err(error) => Err(error),
                    };
                    if let Err(error) = result {
                        tracing::warn!(%error, "the remote monitor could not be recovered");
                    }
                }
            })?;
        Ok(Self {
            output,
            mode: (width, height, rate, hdr),
            guard: Some(guard),
            _stop: Some(stop),
        })
    }
}
