//! macOS display services behind the API of `butterpollo-win-display`.
//!
//! Display discovery reads the live desktop through CoreGraphics without requesting any macOS
//! permission. Stream leases own SDR virtual displays and their display sleep assertions.
#![cfg(target_os = "macos")]
#![warn(clippy::undocumented_unsafe_blocks)]
#![warn(clippy::print_stdout, clippy::print_stderr)]

pub mod awake;
pub(crate) mod cg;
pub mod display;
pub mod display_arrangement;
pub mod display_recovery;
pub mod hdr_profile;
pub(crate) mod helper;
pub mod privacy_curtain;

fn lock<T>(mutex: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
