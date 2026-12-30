//! One local capture-only USB peripheral, owned by the forwarding thread.
use super::{Policy, ROLES, defaults_for, endpoints_for};
use crate::input::UsbipDriver;
use anyhow::{Context, Result, bail, ensure};
use butterpollo_input_policy::{
    usb_microphone::{Microphone, NAME},
    usbip::attached::AttachedPad,
};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::eCapture;

pub struct Usb<F>
where
    F: FnMut(&mut [f32]) + Send + 'static,
{
    device: AttachedPad<Microphone<F>, UsbipDriver, (), ()>,
    pub id: String,
    _timer: Timer,
}

fn endpoint() -> Result<Option<String>> {
    Ok(endpoints_for(eCapture)?
        .into_iter()
        .find(|e| e.adapter.eq_ignore_ascii_case(NAME))
        .map(|e| e.id))
}

impl<F: FnMut(&mut [f32]) + Send + 'static> Usb<F> {
    pub fn attach(read: F) -> Result<Self> {
        let driver = UsbipDriver::find()
            .context("Install USB audio and haptics support in Rubylight Setup.")?;
        ensure!(
            endpoint()?.is_none(),
            "Rubylight Microphone is already connected."
        );
        let before = defaults_for(eCapture)?;
        // A microphone-only session or the console test can run without
        // the stream's 1 ms timer. A coarse wait batches 10 ms requests.
        let timer = Timer::start();
        let device = AttachedPad::<_, _, (), ()>::plug(
            driver,
            Microphone::new(read),
            Duration::from_millis(1),
        )?;
        let start = Instant::now();
        loop {
            if let Some(id) = endpoint()? {
                let current = defaults_for(eCapture)?;
                for (i, old) in before.iter().enumerate() {
                    if current[i].as_ref() == Some(&id)
                        && let Some(old) = old
                    {
                        Policy::new()?.set_default(old, ROLES[i])?;
                    }
                }
                return Ok(Self {
                    device,
                    id,
                    _timer: timer,
                });
            }
            if start.elapsed() > Duration::from_secs(10) {
                bail!(
                    "Windows did not enable Rubylight Microphone. Check USB audio support in Device Manager."
                );
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    pub fn linked(&self) -> bool {
        self.device.linked()
    }
}

struct Timer(bool);
impl Timer {
    fn start() -> Self {
        // SAFETY: a successful request is paired with timeEndPeriod in Drop.
        Self(unsafe { windows::Win32::Media::timeBeginPeriod(1) } == 0)
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: the matching request succeeded for this process.
            unsafe { windows::Win32::Media::timeEndPeriod(1) };
        }
    }
}

use super::super::notify::EndpointWatch;
use super::{MicrophoneRoute, microphone_path, microphone_pending};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Arm before plug, then move this guard after the device on the stack
/// so normal restoration runs while Windows still sees the USB endpoint.
pub struct UsbRoute {
    route: MicrophoneRoute,
    changed: Arc<AtomicBool>,
    _watch: EndpointWatch,
}
impl UsbRoute {
    pub fn prepare(directory: &std::path::Path) -> Result<Self> {
        let changed = Arc::new(AtomicBool::new(false));
        let flag = changed.clone();
        let watch = EndpointWatch::new_restore_watch(
            Arc::new(|| {}),
            Arc::new(move || flag.store(true, Ordering::Release)),
        )?;
        Ok(Self {
            route: MicrophoneRoute::begin(directory, true)?,
            changed,
            _watch: watch,
        })
    }

    pub fn select(&self, id: &str) -> Result<()> {
        let directory = &self.route.directory;
        let mut journal =
            microphone_pending(directory)?.context("missing USB microphone journal")?;
        id.clone_into(&mut journal.applied);
        butterpollo_session::state::write_json(&microphone_path(directory), &Some(&journal))?;
        let policy = Policy::new()?;
        for index in journal.apply(&defaults_for(eCapture)?) {
            policy.set_default(id, ROLES[index])?;
        }
        Ok(())
    }

    pub fn observe(&self) -> Result<()> {
        if !self.changed.swap(false, Ordering::AcqRel) {
            return Ok(());
        }
        let read = self.keep_choices();
        if read.is_err() {
            self.changed.store(true, Ordering::Release);
        }
        read
    }

    fn keep_choices(&self) -> Result<()> {
        let directory = &self.route.directory;
        let mut journal =
            microphone_pending(directory)?.context("missing USB microphone journal")?;
        let current = defaults_for(eCapture)?;
        // Read presence last. A fallback after unplug isn't a manual choice.
        if endpoint()?.as_ref() == Some(&journal.applied) && journal.observe_selection(&current) {
            butterpollo_session::state::write_json(&microphone_path(directory), &Some(&journal))?;
        }
        Ok(())
    }
}
