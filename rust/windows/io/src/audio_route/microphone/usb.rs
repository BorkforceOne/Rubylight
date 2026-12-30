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
