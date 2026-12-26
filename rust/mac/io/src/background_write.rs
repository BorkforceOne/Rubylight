//! Free space and thread priority for the host's own file writers.
use std::{io, os::fd::AsRawFd, path::Path};

/// Free and total bytes of an open file's file system for an unprivileged user.
pub(crate) fn volume_bytes_of(file: &impl AsRawFd) -> io::Result<(u64, u64)> {
    // SAFETY: the descriptor is open and the structure is live.
    unsafe {
        let mut stat: libc::statfs = std::mem::zeroed();
        if libc::fstatfs(file.as_raw_fd(), &mut stat) != 0 {
            return Err(io::Error::last_os_error());
        }
        // `statvfs` counts blocks in 32 bits, too few for a big drive.
        let size = u64::from(stat.f_bsize);
        Ok((stat.f_bavail * size, stat.f_blocks * size))
    }
}
/// The bytes the host may still write to `folder`'s volume.
pub fn free_bytes(folder: &Path) -> io::Result<u64> {
    volume_bytes_of(&std::fs::File::open(folder)?).map(|(free, _)| free)
}

/// Lowers the calling thread for good: background work for the scheduler, and disk access that
/// waits for everybody else's.
pub fn lower_current_thread() {
    const DISK: i32 = 0;
    const THREAD: i32 = 1;
    const UTILITY: i32 = 4;
    unsafe extern "C" {
        fn setiopolicy_np(kind: i32, scope: i32, policy: i32) -> i32;
    }
    // SAFETY: both calls take plain numbers and only change the calling thread.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
        setiopolicy_np(DISK, THREAD, UTILITY);
    }
}
