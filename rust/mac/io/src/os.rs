//! The parts of `std::os::windows` that the host crates use, with the Unix meaning Linux gives them.
#[path = "../../../linux/io/src/os.rs"]
mod shared;
pub use shared::*;
