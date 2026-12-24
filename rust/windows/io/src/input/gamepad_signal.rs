//! Native wait events shared by the controller queue and ViGEm feedback.
use std::{
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    time::Duration,
};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_FAILED},
    System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects},
};

pub(super) type WaitSource = HANDLE;
pub(super) struct Signal(OwnedHandle);

impl Signal {
    pub(super) fn new() -> io::Result<Self> {
        Self::create(false)
    }

    fn create(manual: bool) -> io::Result<Self> {
        // SAFETY: CreateEventW returns a fresh unnamed event, transferred to one owner.
        unsafe {
            let event = CreateEventW(None, manual, false, None).map_err(io::Error::other)?;
            Ok(Self(OwnedHandle::from_raw_handle(event.0)))
        }
    }

    pub(super) fn source(&self) -> WaitSource {
        HANDLE(self.0.as_raw_handle())
    }

    pub(super) fn set(&self) -> windows::core::Result<()> {
        // SAFETY: self owns the event through this call.
        unsafe { SetEvent(self.source()) }
    }

    #[cfg(test)]
    pub(super) fn manual() -> io::Result<Self> {
        Self::create(true)
    }

    #[cfg(test)]
    pub(super) fn reset(&self) -> windows::core::Result<()> {
        // SAFETY: self owns the event through this call.
        unsafe { windows::Win32::System::Threading::ResetEvent(self.source()) }
    }
}

pub(super) fn wait(
    sources: &mut [WaitSource],
    timeout: Option<Duration>,
) -> windows::core::Result<()> {
    // Round up so an early return cannot turn a deadline into a busy loop.
    let ms = timeout.map_or(INFINITE, |timeout| {
        u32::try_from(timeout.as_micros().div_ceil(1000))
            .map_or(INFINITE - 1, |ms| ms.min(INFINITE - 1))
    });
    // SAFETY: the shared wake event and the driver's events remain owned by the
    // worker while it waits. No other thread can close the driver's handles.
    if unsafe { WaitForMultipleObjects(sources, false, ms) } == WAIT_FAILED {
        return Err(windows::core::Error::from_thread());
    }
    Ok(())
}
