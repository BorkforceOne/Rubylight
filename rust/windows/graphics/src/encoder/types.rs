//! Graphics device selection, error formatting
//! (`SizeTooLarge`, AMF/NVENC/QSV failure guidance), and cursor focus helpers.

#[cfg(target_os = "linux")]
use super::check::probe_device;
use crate::capture::GpuImage;
#[cfg(windows)]
use anyhow::Context;
use anyhow::Result;
#[cfg(windows)]
use butterpollo_media_policy::WarningSink;
use butterpollo_media_policy::encoder_gpu;

pub use butterpollo_media_policy::encoded::{Encoded, NotOnThisGpu, SizeTooLarge, Unit};

/// The device a check of several codecs hands from one encoder to the next. On Linux the
/// selected render node is shared for the whole check. On Windows only an Intel GPU's is
/// kept: Quick Sync converts on D3D11, and the driver translates the conversion's shader for every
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
        if cfg!(target_os = "linux") || encoder_gpu::is_intel(device.vendor) {
            self.0 = Some(device.clone());
        }
        Ok(device)
    }
}

/// The GPU the encoding adapter setting names, as capture opens it; the display's own GPU only
/// when nothing is set. A Radeon beside another card that drives the monitor must probe on the
/// Radeon.
#[cfg(windows)]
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
#[cfg(windows)]
pub(super) fn size_failed(
    error: &anyhow::Error,
    encoder: &str,
    adapter: &str,
) -> Option<anyhow::Error> {
    let size = error.downcast_ref::<SizeTooLarge>()?;
    Some(anyhow::anyhow!(
        "{encoder} could not start on {adapter}: {size}"
    ))
}

/// Whether an AMF encoder that failed with a compute queue is tried again on
/// the graphics queue: not for a size the encoder cannot take on any queue.
#[cfg(windows)]
pub(super) fn retries_on_graphics(error: &anyhow::Error) -> bool {
    error.downcast_ref::<SizeTooLarge>().is_none()
}

/// What a stream reports when AMF does not start on `adapter`.
#[cfg(windows)]
pub(super) fn amf_failed(error: anyhow::Error, adapter: &str) -> anyhow::Error {
    if let Some(size) = size_failed(&error, "AMF", adapter) {
        return size;
    }
    error.context(format!(
        "AMF could not start on {adapter}. If Windows is at the sign-in screen or an RDP session was disconnected, sign in to and unlock the console session, then retry. Otherwise update the AMD graphics driver or select another codec on the device"
    ))
}

/// What a stream reports when NVENC does not start on `adapter`.
#[cfg(windows)]
pub(super) fn nvenc_failed(error: anyhow::Error, adapter: &str) -> anyhow::Error {
    if let Some(size) = size_failed(&error, "NVENC", adapter) {
        return size;
    }
    if let Some(missing) = error.downcast_ref::<NotOnThisGpu>() {
        return anyhow::anyhow!("NVENC could not start on {adapter}: {missing}");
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
#[cfg(windows)]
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

/// Rubylight encodes only on an AMD, NVIDIA or Intel GPU. A device on another
/// vendor's GPU is refused in words, naming the GPU to use when the PC has
/// one, and never handed to an encoder to fail obscurely.
pub(super) fn require_encoding_gpu(device: &crate::capture::Device) -> Result<()> {
    if encoder_gpu::encodes(device.vendor) {
        return Ok(());
    }
    require_encoding_among(
        &device.display.adapter,
        device.vendor,
        &crate::capture::gpus().unwrap_or_default(),
    )
}
pub(super) fn require_encoding_among(
    name: &str,
    vendor: u32,
    gpus: &[crate::capture::Gpu],
) -> Result<()> {
    let all = crate::capture::gpu_adapters(gpus);
    let adapter = encoder_gpu::Adapter {
        name: name.into(),
        vendor,
    };
    Ok(encoder_gpu::check_adapter(&adapter, &all)?)
}
/// AMF, NVENC or QSV for this device and the `encoder` setting
/// ([`butterpollo_media_policy::encoder_policy::backend`]).
pub(super) fn backend(
    device: &crate::capture::Device,
    tuning: &butterpollo_config::config::Config,
    stream: &butterpollo_media_policy::rtsp::Negotiated,
) -> Result<&'static str> {
    let backend = butterpollo_media_policy::encoder_policy::backend(
        tuning.get("encoder", "auto"),
        device.vendor,
        &device.display.adapter,
    )?;
    butterpollo_media_policy::encoder_policy::check_hdr(backend, stream)?;
    Ok(backend)
}

/// Preserve startup warnings when the selected encoder adopts the session's
/// shared reporter; future encoder warnings must use that same reporter too.
#[cfg(windows)]
pub(super) fn attach_warnings(
    current: &mut std::sync::Arc<dyn WarningSink>,
    reported: &std::sync::Arc<dyn WarningSink>,
) {
    current.replay(&**reported);
    *current = reported.clone();
}

/// The visible cursor's hotspot in `target` pixels, for `centre` focus. Centering on the
/// hotspot (clamped inside the cursor bitmap) keeps the 128 px ROI ring locked on what the
/// user is actually pointing at, rather than biased down-right for top-left arrow sprites.
pub fn focus_cursor(image: &GpuImage, (width, height): (u32, u32)) -> Option<(i32, i32)> {
    let cursor = image.cursor.as_ref()?;
    Some(scale_cursor_hotspot(
        cursor.position,
        cursor.hotspot,
        (cursor.width, cursor.height),
        (image.width, image.height),
        (width, height),
    ))
}

/// Maps a cursor hotspot from `source` capture coordinates into `target` encoded picture
/// pixels, matching the aspect-preserving letterbox placement used by `color.hlsl`
/// (`butterpollo_media_policy::display_policy::letterbox`). The hotspot offset is clamped
/// inside `size` and the resulting source pixel is clamped inside `source`.
pub fn scale_cursor_hotspot(
    position: [i32; 2],
    hotspot: [i32; 2],
    size: (u32, u32),
    source: (u32, u32),
    target: (u32, u32),
) -> (i32, i32) {
    if source.0 == 0 || source.1 == 0 || target.0 == 0 || target.1 == 0 {
        return (0, 0);
    }
    let (ox, oy, pw, ph) = butterpollo_media_policy::display_policy::letterbox(source, target);
    let scale = |pos: i32, hot: i32, extent: u32, src: u32, offset: u32, active: u32| -> i32 {
        if active == 0 {
            return offset as i32;
        }
        let hot_offset = if extent > 0 {
            hot.clamp(0, extent.saturating_sub(1) as i32)
        } else {
            0
        };
        let src_coord = (i64::from(pos) + i64::from(hot_offset)).clamp(0, i64::from(src) - 1);
        let scaled = ((src_coord * i64::from(active) + i64::from(src) / 2) / i64::from(src))
            .min(i64::from(active - 1));
        (i64::from(offset) + scaled) as i32
    };
    (
        scale(position[0], hotspot[0], size.0, source.0, ox, pw),
        scale(position[1], hotspot[1], size.1, source.1, oy, ph),
    )
}

#[cfg(test)]
mod tests {
    use super::scale_cursor_hotspot;

    #[test]
    fn focus_cursor_scales_clamped_hotspot_into_target_pixels() {
        // Top-left arrow (hotspot 0,0) on a 3840x2160 desktop scaled to 1920x1080.
        assert_eq!(
            scale_cursor_hotspot([1000, 500], [0, 0], (64, 64), (3840, 2160), (1920, 1080)),
            (500, 250)
        );
        // Centered crosshair cursor (hotspot 16,16) at 1:1.
        assert_eq!(
            scale_cursor_hotspot([400, 300], [16, 16], (32, 32), (1920, 1080), (1920, 1080)),
            (416, 316)
        );
        // Out-of-bounds hotspot clamps inside the bitmap.
        assert_eq!(
            scale_cursor_hotspot([100, 200], [99, -5], (32, 32), (1920, 1080), (1920, 1080)),
            (131, 200)
        );
        // Zero-sized source or target returns (0, 0) safely.
        assert_eq!(
            scale_cursor_hotspot([100, 200], [4, 4], (32, 32), (0, 1080), (1920, 1080)),
            (0, 0)
        );
        assert_eq!(
            scale_cursor_hotspot([100, 200], [4, 4], (32, 32), (1920, 1080), (1920, 0)),
            (0, 0)
        );
    }

    #[test]
    fn scale_cursor_hotspot_respects_letterboxing_and_pillarboxing() {
        // 21:9 (2560x1080) -> 16:9 (1920x1080): letterbox places active rect at (0, 134, 1920, 810).
        assert_eq!(
            scale_cursor_hotspot([0, 0], [0, 0], (32, 32), (2560, 1080), (1920, 1080)),
            (0, 134)
        );
        assert_eq!(
            scale_cursor_hotspot([1280, 540], [0, 0], (32, 32), (2560, 1080), (1920, 1080)),
            (960, 539)
        );
        assert_eq!(
            scale_cursor_hotspot([2559, 1079], [0, 0], (32, 32), (2560, 1080), (1920, 1080)),
            (1919, 943)
        );
        // Off-screen cursor coordinates clamp inside the active picture, never into black bars.
        assert_eq!(
            scale_cursor_hotspot([-20, -20], [0, 0], (32, 32), (2560, 1080), (1920, 1080)),
            (0, 134)
        );
        assert_eq!(
            scale_cursor_hotspot([2600, 1200], [31, 31], (32, 32), (2560, 1080), (1920, 1080)),
            (1919, 943)
        );

        // 4:3 (1440x1080) -> 16:9 (1920x1080): pillarbox places active rect at (240, 0, 1440, 1080).
        assert_eq!(
            scale_cursor_hotspot([0, 0], [0, 0], (32, 32), (1440, 1080), (1920, 1080)),
            (240, 0)
        );
        assert_eq!(
            scale_cursor_hotspot([720, 540], [0, 0], (32, 32), (1440, 1080), (1920, 1080)),
            (960, 540)
        );
        assert_eq!(
            scale_cursor_hotspot([1439, 1079], [0, 0], (32, 32), (1440, 1080), (1920, 1080)),
            (1679, 1079)
        );
    }
}
