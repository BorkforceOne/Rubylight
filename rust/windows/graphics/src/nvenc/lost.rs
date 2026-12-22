//! A session whose Direct3D device is lost: how it is noticed and how the
//! session closes.
//!
//! Ordinary teardown sends an end-of-stream picture and waits for frames. On a
//! lost device that hands the driver new work for a device that is gone, and a
//! D3D11 completion event never signals. `nvEncodeAPI.h` asks for less after
//! `NV_ENC_ERR_DEVICE_NOT_EXIST`: free the input and output buffers, destroy
//! the session and open another. Each step is logged first, so that a log that
//! ends here names the driver call it ended in.

use super::*;
use crate::device_loss::DeviceLost;

/// The longest one wait for a frame lasts before the device is looked at again.
pub(super) const LOSS_CHECK: Duration = Duration::from_millis(100);
/// Statuses that say the device or the session is gone, whatever Direct3D says.
const GONE: [NVENCSTATUS; 5] = [
    _NVENCSTATUS_NV_ENC_ERR_NO_ENCODE_DEVICE,
    _NVENCSTATUS_NV_ENC_ERR_INVALID_ENCODERDEVICE,
    _NVENCSTATUS_NV_ENC_ERR_INVALID_DEVICE,
    _NVENCSTATUS_NV_ENC_ERR_DEVICE_NOT_EXIST,
    _NVENCSTATUS_NV_ENC_ERR_ENCODER_NOT_INITIALIZED,
];

pub(super) type Probe = Box<dyn Fn() -> Option<DeviceLost>>;

/// Asks the device the session opens on ([`directx_device`]): the D3D12
/// conversion's, or the capture's, which CUDA works on as well.
pub(super) fn probe(converter: Option<&crate::compute::Converter>, gpu: &Device) -> Probe {
    match converter {
        Some(converter) => {
            let device = converter.compute().device.clone();
            Box::new(move || DeviceLost::d3d12(&device))
        }
        None => {
            let device = gpu.device.clone();
            Box::new(move || DeviceLost::d3d11(&device))
        }
    }
}

/// The driver's status in `error`, if a driver call failed.
fn status(error: &anyhow::Error) -> Option<NVENCSTATUS> {
    error
        .downcast_ref::<runtime::DriverError>()
        .map(runtime::DriverError::status)
}
/// The driver no longer knows the device or the session: nothing more is asked
/// of it.
pub(super) fn session_gone(error: &anyhow::Error) -> bool {
    status(error).is_some_and(|status| GONE.contains(&status))
}
/// The GPU has no memory left, which a reset would only ask more of.
pub(super) fn out_of_memory(error: &anyhow::Error) -> bool {
    status(error) == Some(_NVENCSTATUS_NV_ENC_ERR_OUT_OF_MEMORY)
}

impl Session {
    pub(super) fn watch_device(&mut self, probe: Probe) {
        self.probe = Some(probe);
    }
    pub(super) fn device_lost(&self) -> Option<DeviceLost> {
        self.probe.as_ref().and_then(|probe| probe())
    }
    /// Fails with the [`DeviceLost`] the host recovers from.
    pub(super) fn alive(&self) -> Result<()> {
        match self.device_lost() {
            Some(loss) => Err(anyhow::Error::new(loss).context("NVENC's device is gone")),
            None => Ok(()),
        }
    }
    /// Close without an end-of-stream picture and without waiting for frames.
    /// The driver's DLL stays loaded: a thread of the driver may still be in
    /// it. Returns `false` if resources stay until the host exits.
    pub(super) fn close_lost(&mut self, wait: Duration) -> bool {
        let started = Instant::now();
        tracing::warn!(
            in_flight = self.pending.len(),
            inputs = self.slots.len(),
            d3d12 = self.d3d12.is_some(),
            output_thread = self.output_thread.is_some(),
            "NVENC lost its device; closing the session without waiting for its frames"
        );
        std::mem::forget(self._runtime.clone());
        let stopped = self
            .output_thread
            .take()
            .is_none_or(|worker| worker.stop_within(wait));
        // A removed fence counts as idle. The driver may still be at work on a
        // device that is lost in another way.
        let idle = stopped && self.wait_lost_idle(wait);
        let mut clean = false;
        if idle {
            let _guard = self.enter().unwrap_or_else(|error| {
                tracing::warn!(%error, "CUDA context unavailable for a lost NVENC session");
                None
            });
            tracing::info!("NVENC releases the inputs of the lost device");
            for slot in &mut self.slots {
                if let Err(error) = cleanup_slot(&self.functions, self.raw, self.api, slot) {
                    tracing::warn!(%error, "NVENC input cleanup deferred to session destruction");
                }
            }
            tracing::info!("NVENC destroys the session of the lost device");
            // SAFETY: `self.raw` is non-null (`close_with_wait` checked it), no other thread uses
            // it any more, and it is cleared below.
            let status = unsafe { (self.functions.nvEncDestroyEncoder.unwrap())(self.raw) };
            clean = status == SUCCESS;
        }
        if !clean {
            tracing::error!(
                output_thread_stopped = stopped,
                idle,
                "NVENC could not close the session of a lost device; its resources stay until the host exits"
            );
            self.retain();
        }
        self.raw = ptr::null_mut();
        self.probe = None;
        self.slots.clear();
        self.pending.clear();
        tracing::info!(
            clean,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "NVENC session of the lost device closed"
        );
        clean
    }
    /// [`Self::wait_d3d12_idle`] with no frames left to collect.
    fn wait_lost_idle(&mut self, wait: Duration) -> bool {
        // Collecting would lock an output of the lost device.
        let pending = std::mem::take(&mut self.pending);
        let idle = self.wait_d3d12_idle(wait);
        self.pending = pending;
        idle
    }
}
