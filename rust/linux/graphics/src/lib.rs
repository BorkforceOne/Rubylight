//! Linux graphics services behind the API of `butterpollo-win-graphics`.
//!
//! Hardware-independent probing and driver settings live in the host-facing facade.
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
pub mod process_info;
pub mod rtx_video;
pub mod telemetry;
pub mod timing;
pub mod truehdr;
pub mod vulkan;

pub use butterpollo_media_policy::{frame_pool, overlay};
/// Process lifetime and file locking for the driver-settings journal.
pub mod radeon {
    pub mod owner;
}
