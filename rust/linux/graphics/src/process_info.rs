//! Linux process operations for graphics helpers.

use anyhow::Result;

/// Names the account that a journal's entries belong to.
pub fn own_sid() -> Result<String> {
    // SAFETY: a query without arguments that cannot fail.
    Ok(format!("uid:{}", unsafe { libc::getuid() }))
}

/// Exit the codec worker after acknowledgement, skipping native driver teardown.
pub fn exit_worker() -> ! {
    // SAFETY: _exit ends this process without running any exit handlers.
    unsafe { libc::_exit(0) }
}
