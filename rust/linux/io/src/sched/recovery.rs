//! SIGXCPU names the process. Give a sleeping peer one chance to return to
//! realtime after the immediate process-wide demotion. Never raise a spinner.
use super::{REALTIME, RESET_ON_FORK, make_realtime};
use std::sync::{
    Mutex, Once,
    atomic::{AtomicI32, Ordering},
};

static WAKE: AtomicI32 = AtomicI32::new(-1);
// A guard clears its slot before restoring the original policy. Holding only
// the individual lock keeps a slow rtkit call off unrelated threads.
static RETRY: [Mutex<i32>; REALTIME.len()] = [const { Mutex::new(0) }; REALTIME.len()];

pub(super) fn arm(slot: usize, priority: i32) {
    *RETRY[slot].lock().unwrap_or_else(|e| e.into_inner()) = priority;
}

pub(super) fn start() {
    static START: Once = Once::new();
    START.call_once(|| {
        // SAFETY: eventfd returns a new descriptor or -1. The process owns it
        // for the lifetime of the signal handler.
        let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC) };
        if fd < 0 {
            return;
        }
        if std::thread::Builder::new()
            .name("rt-recovery".into())
            .spawn(move || monitor(fd))
            .is_ok()
        {
            WAKE.store(fd, Ordering::Release);
        } else {
            // SAFETY: the descriptor was never published.
            unsafe { libc::close(fd) };
        }
    });
}

/// Async-signal-safe. The handler restores errno.
pub(super) fn notify() {
    let fd = WAKE.load(Ordering::Acquire);
    if fd >= 0 {
        let one = 1_u64;
        // SAFETY: write takes the eight bytes of a live counter. An eventfd
        // cannot fill at one notification per realtime overrun.
        unsafe { libc::write(fd, (&raw const one).cast(), 8) };
    }
}

fn monitor(fd: i32) {
    let mut count = 0_u64;
    loop {
        // SAFETY: this is the only reader, with an eight-byte destination.
        if unsafe { libc::read(fd, (&raw mut count).cast(), 8) } < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
        for (index, slot) in REALTIME.iter().enumerate() {
            let mut priority = RETRY[index].lock().unwrap_or_else(|e| e.into_inner());
            let tid = slot.load(Ordering::Acquire);
            if *priority == 0 || tid == 0 {
                continue;
            }
            // SAFETY: a departed thread simply returns an error.
            let policy = unsafe { libc::sched_getscheduler(tid) };
            if policy & !RESET_ON_FORK != libc::SCHED_OTHER {
                continue;
            }
            let retry = std::mem::take(&mut *priority);
            // The thread must have blocked since the demotion. Runnable,
            // stopped and uninterruptible tasks stay at normal priority.
            if std::fs::read_to_string(format!("/proc/self/task/{tid}/stat")).is_ok_and(|stat| {
                stat.rsplit_once(") ")
                    .is_some_and(|(_, fields)| fields.starts_with("S "))
            }) {
                make_realtime(tid, retry);
            }
        }
        tracing::warn!(
            count,
            "realtime CPU limit reached, retried sleeping threads once"
        );
    }
}
