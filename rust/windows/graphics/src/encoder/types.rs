//! Windows encoder device selection and AMF, NVENC and Quick Sync failure guidance.

use anyhow::{Context, Result};
use butterpollo_media_policy::{WarningSink, encoder_gpu};

pub use butterpollo_media_policy::encoded::{Encoded, NotOnThisGpu, SizeTooLarge, Unit};

/// A check of several codecs keeps the device from one encoder to the next
/// only on an Intel GPU: Quick Sync converts on D3D11, and the driver translates the conversion's shader for every
/// device again, seven seconds a codec on a UHD 620 (#257). Any other one only passes from
/// [`Self::next_gpu`] to the encoder it was asked for. Drop it with the check, because Windows
/// hands out a stale adapter while a device older than a new display exists.
#[derive(Default)]
pub struct SharedDevice(Option<crate::capture::Device>);
impl SharedDevice {
    /// The graphics card and driver the next encoder opens on
    /// ([`crate::encoder::Encoder::new_checking`]), which takes over the device opened here.
    pub fn next_gpu(
        &mut self,
        display: &str,
        tuning: &butterpollo_config::config::Config,
    ) -> Result<butterpollo_media_policy::encoder_start::Gpu> {
        let device = self.open(|| probe_device(display, tuning))?;
        let gpu = crate::host_diag::capture_gpu(&device);
        self.0 = Some(device);
        Ok(gpu)
    }
    pub(super) fn open(
        &mut self,
        make: impl FnOnce() -> Result<crate::capture::Device>,
    ) -> Result<crate::capture::Device> {
        let kept = self
            .0
            .take()
            .filter(|gpu| crate::device_loss::DeviceLost::capture(gpu).is_none());
        let device = match kept {
            Some(device) => device,
            None => make()?,
        };
        if encoder_gpu::is_intel(device.vendor) {
            self.0 = Some(device.clone());
        }
        Ok(device)
    }
}

/// The GPU the encoding adapter setting names, as capture opens it; the display's own GPU only
/// when nothing is set. A Radeon beside another card that drives the monitor must probe on the
/// Radeon.
pub(super) fn probe_device(
    display: &str,
    tuning: &butterpollo_config::config::Config,
) -> Result<crate::capture::Device> {
    crate::capture::Device::for_probe(
        display,
        tuning.get("adapter_name", ""),
        tuning.get("adapter_pnp_id", ""),
        tuning.get("capture", "auto"),
    )
    .context("the encoder could not open the configured GPU. If Windows is at the sign-in screen or an RDP session was disconnected, sign in to and unlock the console session, then retry. Otherwise check the adapter setting")
}

/// The size error in `error`, said once with the adapter, in place of the
/// driver and sign-in advice that does not apply to it.
pub(super) fn size_failed(
    error: &anyhow::Error,
    encoder: &str,
    adapter: &str,
) -> Option<anyhow::Error> {
    let size = error.downcast_ref::<SizeTooLarge>()?;
    Some(
        anyhow::Error::new(size.clone()).context(format!("{encoder} could not start on {adapter}")),
    )
}

/// Whether an AMF encoder that failed with a compute queue is tried again on
/// the graphics queue. Queue choice cannot change a size limit or let
/// two encoders open at once.
pub(super) fn retries_on_graphics(error: &anyhow::Error) -> bool {
    !error.is::<SizeTooLarge>() && !error.is::<crate::amf::OpeningBusy>()
}

/// What a stream reports when AMF does not start on `adapter`.
pub(super) fn amf_failed(error: anyhow::Error, adapter: &str) -> anyhow::Error {
    if error.is::<crate::amf::OpeningBusy>() || error.is::<NotOnThisGpu>() {
        return error.context(format!("AMF could not start on {adapter}"));
    }
    if let Some(size) = size_failed(&error, "AMF", adapter) {
        return size;
    }
    error.context(format!(
        "AMF could not start on {adapter}. If Windows is at the sign-in screen or an RDP session was disconnected, sign in to and unlock the console session, then retry. Otherwise update the AMD graphics driver or select another codec on the device"
    ))
}

/// What a stream reports when NVENC does not start on `adapter`.
pub(super) fn nvenc_failed(error: anyhow::Error, adapter: &str) -> anyhow::Error {
    if let Some(size) = size_failed(&error, "NVENC", adapter) {
        return size;
    }
    // Still a [`NotOnThisGpu`], so that the startup check can tell it from a driver at fault.
    if let Some(missing) = error.downcast_ref::<NotOnThisGpu>() {
        return NotOnThisGpu(format!("NVENC could not start on {adapter}: {missing}")).into();
    }
    // The cause names the apps holding the sessions; a driver update or
    // signing in frees none.
    if crate::nvenc::session_limit(&error) {
        return error.context(format!(
            "NVENC could not start on {adapter}. Close the app recording or streaming with it, then retry"
        ));
    }
    error.context(format!(
        "NVENC could not start on {adapter}. If Windows is at the sign-in screen or an RDP session was disconnected, sign in to and unlock the console session, then retry. Otherwise update the NVIDIA graphics driver or select another codec on the device"
    ))
}

/// What a stream reports when Intel Quick Sync does not start on `adapter`.
pub(super) fn qsv_failed(error: anyhow::Error, adapter: &str) -> anyhow::Error {
    if let Some(size) = size_failed(&error, "Intel Quick Sync", adapter) {
        return size;
    }
    // Still a [`NotOnThisGpu`], so that the startup check can tell it from a driver at fault.
    if let Some(missing) = error.downcast_ref::<NotOnThisGpu>() {
        return NotOnThisGpu(format!(
            "Intel Quick Sync could not start on {adapter}: {missing}"
        ))
        .into();
    }
    error.context(format!(
        "Intel Quick Sync could not start on {adapter}. If Windows is at the sign-in screen or an RDP session was disconnected, sign in to and unlock the console session, then retry. Otherwise update the Intel graphics driver or select another codec on the device"
    ))
}

/// Select the requested backend on this adapter. Enumerate other cards only
/// if the selected one cannot encode.
pub(super) fn backend(
    device: &crate::capture::Device,
    tuning: &butterpollo_config::config::Config,
    stream: &butterpollo_media_policy::rtsp::Negotiated,
) -> Result<&'static str> {
    butterpollo_media_policy::encoder_policy::for_stream(
        tuning.get("encoder", "auto"),
        device.vendor,
        &device.display.adapter,
        stream,
        || crate::capture::gpu_adapters(&crate::capture::gpus().unwrap_or_default()),
    )
}

/// Preserve startup warnings when the selected encoder adopts the session's
/// shared reporter; future encoder warnings must use that same reporter too.
pub(super) fn attach_warnings(
    current: &mut std::sync::Arc<dyn WarningSink>,
    reported: &std::sync::Arc<dyn WarningSink>,
) {
    current.replay(&**reported);
    *current = reported.clone();
}
