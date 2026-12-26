//! Wall-clock time by the PC's time zone: the C library's, as on Linux.
#[path = "../../../linux/io/src/local_time.rs"]
mod shared;
pub use shared::*;
