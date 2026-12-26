//! The clocks of the I/O modules.
unsafe extern "C" {
    fn clock_gettime_nsec_np(clock: libc::clockid_t) -> u64;
}
/// Nanoseconds since the Mac started: `CLOCK_UPTIME_RAW`, which stands still while it sleeps, or
/// `CLOCK_MONOTONIC_RAW`, which doesn't.
pub(crate) fn nanoseconds(clock: libc::clockid_t) -> u64 {
    // SAFETY: the call takes a plain number.
    unsafe { clock_gettime_nsec_np(clock) }
}
/// Milliseconds on the clock [`std::time::Instant`] and Mach's own time stamps count by.
#[allow(dead_code)]
pub(crate) fn qpc_ms() -> f64 {
    nanoseconds(libc::CLOCK_UPTIME_RAW) as f64 / 1e6
}
