//! macOS capture, encoding and GPU services behind the API of `butterpollo-win-graphics`.
//!
//! Hardware-independent probing and driver settings live in the host-facing facade.
//! What macOS support doesn't cover yet reports itself unavailable. Nothing here pretends to work.
#![cfg(target_os = "macos")]
#![warn(clippy::undocumented_unsafe_blocks)]
#![warn(clippy::print_stdout, clippy::print_stderr)]

pub mod capture;
pub mod compute;
pub mod device_loss;
pub mod encoder;
pub mod ffmpeg;
pub mod foreground;
#[path = "../../../linux/graphics/src/gpu_priority.rs"]
pub mod gpu_priority;
pub mod gpu_probe;
pub mod host_diag;
#[path = "../../../linux/graphics/src/image.rs"]
pub mod image;
#[path = "../../../linux/graphics/src/nvidia_enhance.rs"]
pub mod nvidia_enhance;
#[path = "../../../linux/graphics/src/present_timing.rs"]
pub mod present_timing;
#[path = "../../../linux/graphics/src/process_info.rs"]
pub mod process_info;
#[path = "../../../linux/graphics/src/rtx_video.rs"]
pub mod rtx_video;
pub mod telemetry;
pub mod timing;
#[path = "../../../linux/graphics/src/truehdr.rs"]
pub mod truehdr;
pub mod vulkan;

pub use butterpollo_media_policy::{frame_pool, overlay};

/// Process lifetime and file locking for the driver-settings journal.
pub mod radeon {
    pub mod owner;
}
