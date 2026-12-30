//! ScreenCaptureKit callbacks. Keep one complete picture, even when idle notifications follow it.

use super::{Device, GpuImage};
use crate::timing::Signal;
use anyhow::{Context, Result, bail, ensure};
use objc2::{
    AnyThread, DefinedClass, define_class, msg_send,
    rc::{Retained, autoreleasepool},
};
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_media::{CMClock, CMSampleBuffer};
use objc2_foundation::{NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCFrameStatus, SCStream, SCStreamDelegate, SCStreamFrameInfoDisplayTime,
    SCStreamFrameInfoStatus, SCStreamOutput, SCStreamOutputType,
};
use std::{
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// A blank or suspended display must not leave the last desktop on screen for longer. Silence is
/// no fault: macOS reports a still display as idle for about three seconds, then says nothing
/// until something on it changes.
const STALL: Duration = Duration::from_secs(3);

struct Slot {
    latest: Option<GpuImage>,
    failure: Option<anyhow::Error>,
    /// Since when the display is blank or suspended.
    interrupted: Option<Instant>,
    last_ticks: u64,
}

pub(super) struct Frames {
    gpu: Device,
    signal: Signal,
    slot: Mutex<Slot>,
}

impl Frames {
    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn receive(&self, sample: &CMSampleBuffer) -> Result<()> {
        let detected = Instant::now();
        // SAFETY: Screen samples have a CoreMedia sample attachment dictionary per sample.
        // Its keys are strings. Only the two documented numeric entries are read.
        let (info, status_key, time_key) = unsafe {
            let array = sample
                .sample_attachments_array(false)
                .context("Missing screen frame attachments")?;
            let array =
                CFRetained::cast_unchecked::<CFArray<CFDictionary<CFString, CFType>>>(array);
            (
                array.get(0).context("Empty screen frame attachments")?,
                SCStreamFrameInfoStatus,
                SCStreamFrameInfoDisplayTime,
            )
        };
        let number = |key: &CFString| info.get(key)?.downcast_ref::<CFNumber>()?.as_i64();
        let status = SCFrameStatus(
            number(status_key.as_ref()).context("Missing screen frame status")? as isize,
        );
        match status {
            SCFrameStatus::Complete => {
                let ticks = number(time_key.as_ref())
                    .filter(|&t| t > 0)
                    .context("Missing screen frame display time")?;
                let captured = display_time(ticks as u64)?.min(detected);
                // SAFETY: ScreenCaptureKit supplies a live image sample for this callback.
                // image_buffer retains the CVPixelBuffer independently of the sample.
                let buffer =
                    unsafe { sample.image_buffer() }.context("Missing screen frame pixels")?;
                let image =
                    GpuImage::from_pixel_buffer(self.gpu.clone(), buffer, captured, detected)?;
                ensure!(
                    (image.width, image.height)
                        == (self.gpu.display.width, self.gpu.display.height),
                    "ScreenCaptureKit changed picture size"
                );
                self.publish(image, ticks as u64)
            }
            SCFrameStatus::Idle => {
                self.slot().interrupted = None;
                Ok(())
            }
            SCFrameStatus::Blank | SCFrameStatus::Suspended => {
                self.slot().interrupted.get_or_insert(detected);
                Ok(())
            }
            SCFrameStatus::Started => Ok(()),
            SCFrameStatus::Stopped => bail!("ScreenCaptureKit stopped the display stream"),
            _ => bail!("Unknown screen frame status {}", status.0),
        }
    }

    fn publish(&self, image: GpuImage, ticks: u64) -> Result<()> {
        let mut slot = self.slot();
        // Repeated delivery of a frozen sample must neither spend an origin nor
        // end an interruption. Compare raw ticks before clock conversion jitter.
        if slot.failure.is_none() && ticks > slot.last_ticks {
            slot.last_ticks = ticks;
            slot.interrupted = None;
            let previous = slot.latest.replace(image);
            self.signal.set()?;
            drop(slot);
            drop(previous);
        }
        Ok(())
    }

    fn fail(&self, error: anyhow::Error) {
        if self.gpu.yuv.is_some() && error.is::<super::stream::FormatError>() {
            self.gpu.request.decline();
        }
        let mut slot = self.slot();
        slot.failure.get_or_insert(error);
        slot.latest = None;
        let _ = self.signal.set();
    }

    fn take(&self, now: Instant) -> Result<Option<GpuImage>> {
        let mut slot = self.slot();
        if let Some(error) = &slot.failure {
            bail!("{error:#}");
        }
        if slot
            .interrupted
            .is_some_and(|since| now.saturating_duration_since(since) >= STALL)
        {
            bail!("ScreenCaptureKit stopped delivering display updates");
        }
        self.signal.reset()?;
        Ok(slot.latest.take())
    }
}

/// SCStreamFrameInfoDisplayTime uses Mach ticks, whose length varies with the CPU.
/// Convert the age against the matching CoreMedia clock without assuming Instant's epoch.
fn display_time(ticks: u64) -> Result<Instant> {
    // SAFETY: Both times use the host timebase, and the system clock is always present.
    let (now, age) = unsafe {
        let shown = CMClock::make_host_time_from_system_units(ticks);
        let clock = CMClock::host_time_clock();
        let now = Instant::now();
        (now, clock.time().subtract(shown).seconds())
    };
    ensure!(age.is_finite(), "Invalid screen frame time");
    let age = Duration::try_from_secs_f64(age.max(0.0))?;
    now.checked_sub(age).context("Invalid screen frame time")
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements. All shared callback state is
    // immutable or protected by the slot mutex, including during asynchronous teardown.
    #[unsafe(super = NSObject)]
    #[name = "RubylightScreenOutput"]
    #[ivars = Frames]
    pub(super) struct Output;

    // SAFETY: No additional NSObjectProtocol requirements.
    unsafe impl NSObjectProtocol for Output {}

    // SAFETY: The method matches the SCStreamOutput ABI and borrows the sample only here.
    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn sample(&self, _stream: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            if kind == SCStreamOutputType::Screen {
                autoreleasepool(|_| {
                    if let Err(error) = self.ivars().receive(sample) {
                        self.ivars().fail(error);
                    }
                });
            }
        }
    }

    // SAFETY: The delegate conforms to the documented error callback signature.
    unsafe impl SCStreamDelegate for Output {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _stream: &SCStream, error: &NSError) {
            autoreleasepool(|_| {
                self.ivars().fail(super::stream::capture_error(
                    "ScreenCaptureKit stopped",
                    error,
                ))
            });
        }
    }
);

impl Output {
    pub(super) fn new(gpu: Device) -> Result<Retained<Self>> {
        let object = Self::alloc().set_ivars(Frames {
            gpu,
            signal: Signal::new()?,
            slot: Mutex::new(Slot {
                latest: None,
                failure: None,
                interrupted: None,
                last_ticks: 0,
            }),
        });
        // SAFETY: All Rust ivars are initialized and NSObject's designated initializer is init.
        Ok(unsafe { msg_send![super(object), init] })
    }

    pub(super) fn signal(&self) -> &Signal {
        &self.ivars().signal
    }

    pub(super) fn take(&self) -> Result<Option<GpuImage>> {
        self.ivars().take(Instant::now())
    }

    pub(super) fn ready(&self) -> Result<()> {
        let slot = self.ivars().slot();
        if let Some(error) = &slot.failure {
            if let Some(reason) = error.downcast_ref::<super::stream::Unavailable>() {
                bail!(reason.clone());
            }
            if let Some(format) = error.downcast_ref::<super::stream::FormatError>() {
                bail!(*format);
            }
            bail!("{error:#}");
        }
        ensure!(
            slot.latest.is_some(),
            "ScreenCaptureKit did not deliver its first picture"
        );
        Ok(())
    }

    pub(super) fn fail(&self, error: String) {
        self.ivars().fail(anyhow::Error::msg(error));
    }
}

#[cfg(test)]
mod tests;
