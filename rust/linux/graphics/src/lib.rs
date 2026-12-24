//! Linux graphics services behind the API of `butterpollo-win-graphics`.
//!
//! Modules without a Windows call are upstream's own files. What belongs to a Windows driver
//! (ADLX, NVAPI profiles, RTX Video, D3D12 passes) keeps its API and says that it is not there.
#![cfg(target_os = "linux")]
#![warn(clippy::undocumented_unsafe_blocks)]
#![warn(clippy::print_stdout, clippy::print_stderr)]

pub mod capture;
pub mod compute;
mod cursor;
pub mod device_loss;
pub mod encoder;
pub mod ffmpeg;
pub mod foreground;
pub mod gpu_priority;
pub mod gpu_probe;
pub mod host_diag;
pub mod image;
pub mod kwin;
pub mod nvidia_enhance;
pub mod present_timing;
mod process_info;
pub mod rtx_video;
pub mod telemetry;
pub mod timing;
pub mod truehdr;
pub mod vulkan;

#[path = "../../../windows/graphics/src/codec_probe.rs"]
pub mod codec_probe;
/// The software tone mapper is checked against the reference shader math.
#[cfg(test)]
#[allow(dead_code)]
#[path = "../../../windows/graphics/src/color.rs"]
mod color;
pub use butterpollo_media_policy::frame_pool;
#[path = "../../../windows/graphics/src/graphics_check.rs"]
mod graphics_check;
#[path = "../../../windows/graphics/src/nvidia_profile.rs"]
pub mod nvidia_profile;
#[path = "../../../windows/graphics/src/nvidia_settings.rs"]
pub mod nvidia_settings;
pub use butterpollo_media_policy::overlay;
#[path = "../../../windows/graphics/src/rtx_profiles.rs"]
pub mod rtx_profiles;
#[path = "../../../windows/graphics/src/user_helper.rs"]
// The capture helper's messages; there is no such process here.
#[allow(dead_code)]
pub mod user_helper;

/// The driver panel's logic is upstream's; the drivers' settings behind it are not on Linux.
#[path = "../../../windows/graphics/src/radeon/mod.rs"]
pub mod radeon;

/// Stands in for loading a driver's Windows DLL.
mod nvenc {
    pub(crate) use crate::telemetry::system_library;
}
