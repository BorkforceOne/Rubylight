//! Compile on demand without pausing the display's RGB publications.

use super::direct::Pipeline;
use std::thread::{self, JoinHandle};
use windows::Win32::Graphics::Direct3D12::ID3D12Device;

/// One job and one prepared variant per swap chain. Only immutable device
/// objects cross threads. No acquired surface, ring or command queue does.
#[derive(Default)]
pub(super) struct Warmup {
    pub(super) task: Option<JoinHandle<Option<Pipeline>>>,
    /// Driver registration sequence and variant, never a recycled host ID.
    requested: (u64, bool),
    pub(super) ready: Option<Pipeline>,
}

impl Warmup {
    pub(super) fn busy(&self) -> bool {
        self.task.as_ref().is_some_and(|job| !job.is_finished())
    }

    /// None while a job is still working. A failed build only disables the
    /// requesting generation. The RGB ring is still valid.
    pub(super) fn prepare(
        &mut self,
        device: &ID3D12Device,
        sequence: u64,
        ten_bit: bool,
    ) -> Option<bool> {
        if self.busy() {
            return None;
        }
        if let Some(task) = self.task.take() {
            match task.join().ok().flatten() {
                Some(pipeline) => self.ready = Some(pipeline),
                None if self.requested == (sequence, ten_bit) => return Some(false),
                // The old request was abandoned. An unsuccessful warmup
                // says nothing about the new generation or its format.
                None => {}
            }
        }
        if self.ready.as_ref().is_some_and(|p| p.ten_bit == ten_bit) {
            return Some(true);
        }
        let device = device.clone();
        let job = thread::Builder::new()
            .name("rlvd-color".into())
            .spawn(move || {
                let shader: &[u8] = if ten_bit {
                    include_bytes!(concat!(env!("OUT_DIR"), "/yuv420_pq_scrgb.dxbc"))
                } else {
                    include_bytes!(concat!(env!("OUT_DIR"), "/yuv420_sdr_bgra8.dxbc"))
                };
                Pipeline::new(&device, ten_bit, shader)
                    .inspect_err(|error| {
                        dbglog!("[rlvd] D3D12 color pipeline unavailable: {error:?}")
                    })
                    .ok()
            });
        self.requested = (sequence, ten_bit);
        self.task = job.ok();
        self.task.is_none().then_some(false)
    }
}

impl Drop for Warmup {
    fn drop(&mut self) {
        // The reaper normally waits for completion before dropping a copier.
        // Never detach driver code into WUDFHost on an early return.
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}
