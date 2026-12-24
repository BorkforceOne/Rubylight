//! Decoded H.264 block QP feedback for the focus probe and opt-in measurements.
use super::{Error, ffi};
use std::{ffi::c_void, ptr::NonNull};

pub struct QpReader(NonNull<c_void>);
impl QpReader {
    pub fn open() -> Result<Self, Error> {
        // SAFETY: the decoder is private to this owner and accepts no callbacks.
        NonNull::new(unsafe { ffi::rl_qp_open() })
            .map(Self)
            .ok_or_else(|| Error("the H.264 software decoder cannot read block QP".into()))
    }
    /// Feed one complete picture, starting at an IDR. Each returned QP is biased by one,
    /// so zero still means missing feedback. Pass an empty grid between measurements.
    pub fn read(&mut self, data: &[u8], grid: &mut [u32]) -> Result<(), Error> {
        // SAFETY: FFmpeg copies the packet and the C side checks the grid length before writing.
        let result = unsafe {
            ffi::rl_qp_read(
                self.0.as_ptr(),
                data.as_ptr(),
                data.len(),
                grid.as_mut_ptr(),
                grid.len(),
            )
        };
        if result < 0 {
            return Err(Error(
                "the H.264 decoder returned no usable block QP feedback".into(),
            ));
        }
        Ok(())
    }
}
impl Drop for QpReader {
    fn drop(&mut self) {
        // SAFETY: this is the only owner of the decoder.
        unsafe { ffi::rl_qp_close(self.0.as_ptr()) };
    }
}
