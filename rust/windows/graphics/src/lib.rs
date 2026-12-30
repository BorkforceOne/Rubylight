//! Windows capture, Direct3D colour conversion, AMF/NVENC/Quick Sync/PyroWave encoding, and GPU telemetry.
//!
//! One host API for the Windows and Linux backends. Both use the same probe workers and
//! driver panel. Capture, encoding, native driver calls and OS resources stay in their backend.
#![warn(clippy::undocumented_unsafe_blocks)]
#![warn(clippy::print_stdout, clippy::print_stderr)]

#[cfg(target_os = "linux")]
use rubylight_linux_graphics::process_info;
#[cfg(target_os = "linux")]
pub use rubylight_linux_graphics::{
    compute, device_loss, encoder, ffmpeg, foreground, frame_pool, gpu_priority, gpu_probe,
    host_diag, image, kwin, nvidia_enhance, overlay, present_timing, rtx_video, telemetry, timing,
    truehdr, vulkan,
};
#[cfg(target_os = "linux")]
pub mod capture {
    pub use crate::radeon::panel_driver;
    pub use rubylight_linux_graphics::capture::*;
}
#[cfg(target_os = "macos")]
use rubylight_mac_graphics::process_info;
#[cfg(target_os = "macos")]
pub use rubylight_mac_graphics::{
    compute, device_loss, encoder, ffmpeg, foreground, frame_pool, gpu_priority, gpu_probe,
    host_diag, image, nvidia_enhance, overlay, present_timing, rtx_video, telemetry, timing,
    truehdr, vulkan,
};
#[cfg(target_os = "macos")]
pub mod capture {
    pub use crate::radeon::panel_driver;
    pub use rubylight_mac_graphics::capture::*;
}
#[cfg(any(target_os = "linux", target_os = "macos"))]
mod nvenc {
    /// The profile API requires the Windows driver, independently of NVENC availability.
    pub(crate) fn system_library(name: &str) -> anyhow::Result<libloading::Library> {
        anyhow::bail!("{name} is part of the Windows driver")
    }
}

#[cfg(windows)]
pub(crate) mod adlx_system;
#[cfg(windows)]
pub mod amf;
#[cfg(windows)]
pub mod capture;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod codec_probe;
// The CPU reference tests also run against host-memory images on Linux.
#[cfg(any(windows, all(test, target_os = "linux")))]
pub mod color;
#[cfg(windows)]
pub mod compute;
#[cfg(all(test, target_os = "linux"))]
mod compute_frame_warp_tests;
#[cfg(windows)]
mod cursor;
#[cfg(windows)]
pub mod device_loss;
#[cfg(windows)]
pub mod encoder;
#[cfg(windows)]
pub mod ffmpeg;
#[cfg(windows)]
pub mod foreground;
#[cfg(windows)]
pub use butterpollo_media_policy::frame_pool;
#[cfg(windows)]
mod gpu_color;
#[cfg(windows)]
pub mod gpu_priority;
#[cfg(windows)]
pub mod gpu_probe;
#[cfg(windows)]
mod gpu_time;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod graphics_check;
#[cfg(windows)]
pub mod host_diag;
#[cfg(windows)]
pub mod image;
#[cfg(windows)]
pub mod nvenc;
#[cfg(windows)]
pub mod nvidia_enhance;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod nvidia_profile;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod nvidia_settings;
#[cfg(windows)]
pub mod overlay;
#[cfg(windows)]
pub mod present_timing;
#[cfg(windows)]
pub(crate) mod process_info;
#[cfg(windows)]
pub mod pyrowave;
#[cfg(windows)]
pub mod qsv;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod radeon;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod rtx_profiles;
#[cfg(windows)]
pub mod rtx_video;
#[cfg(windows)]
pub mod telemetry;
#[cfg(windows)]
pub(crate) mod text;
#[cfg(windows)]
pub mod timing;
#[cfg(windows)]
pub mod truehdr;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub mod user_helper;
#[cfg(windows)]
pub mod vulkan;

/// #418: capture (including the helper process) starts before the virtual devices.
/// Only the input owner can tell whether Mouse Keys would take over the keypad.
#[test]
fn streaming_scope_leaves_the_numpad_to_input() {
    assert!(
        !include_str!("timing.rs").contains("SPI_SETMOUSEKEYS"),
        "stream startup must not turn keypad input into mouse commands"
    );
}
