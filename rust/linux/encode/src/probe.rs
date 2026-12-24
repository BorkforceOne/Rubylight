//! A single asynchronous Vulkan fence for the graphics card stall watch.
use super::{Error, ROOM, ffi, text};
use std::{
    cell::Cell,
    ffi::{CString, c_void},
    path::Path,
    ptr::NonNull,
};

pub struct Probe {
    queue: NonNull<c_void>,
    issued: Cell<i32>,
}

impl Probe {
    pub fn open(node: &Path) -> Result<Self, Error> {
        let node = CString::new(node.as_os_str().as_encoded_bytes())
            .map_err(|_| Error("invalid render node".into()))?;
        let mut error = [0; ROOM];
        // SAFETY: both buffers outlive the call. The native side takes no pointers to them.
        let queue = unsafe { ffi::rl_probe_open(node.as_ptr(), error.as_mut_ptr(), ROOM) };
        Ok(Self {
            queue: NonNull::new(queue).ok_or_else(|| text(&error))?,
            issued: Cell::new(0),
        })
    }

    pub fn issue(&self) {
        // SAFETY: only this thread owns the queue. The native side checks for a pending fence.
        self.issued
            .set(unsafe { ffi::rl_probe_issue(self.queue.as_ptr()) });
    }

    pub fn done(&self) -> Result<bool, Error> {
        let issued = self.issued.get();
        let code = if issued < 0 {
            issued
        } else {
            // SAFETY: the queue and its fence live until drop.
            unsafe { ffi::rl_probe_done(self.queue.as_ptr()) }
        };
        match code {
            0 => Ok(true),  // VK_SUCCESS
            1 => Ok(false), // VK_NOT_READY
            _ => Err(Error(format!("GPU probe failed (Vulkan {code})"))),
        }
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        // SAFETY: the only owner closes this once, after all queries.
        unsafe { ffi::rl_convert_close(self.queue.as_ptr()) };
    }
}
