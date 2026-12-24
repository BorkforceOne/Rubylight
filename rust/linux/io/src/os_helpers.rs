//! Clock and thread priority for the I/O modules.
/// CLOCK_MONOTONIC in milliseconds, the clock of every timing record on Linux.
pub(crate) fn qpc_ms() -> f64 {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the out-pointer is live.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    now.tv_sec as f64 * 1000. + now.tv_nsec as f64 / 1e6
}

/// Raises the calling thread above ordinary work while it lives.
#[allow(dead_code)]
pub(crate) struct InputPriority(crate::sched::Raised);
#[allow(dead_code)]
impl InputPriority {
    pub(crate) fn enter() -> Self {
        Self(crate::sched::Raised::realtime(5))
    }
}
