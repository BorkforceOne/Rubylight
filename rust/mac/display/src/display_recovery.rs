//! Display recovery on macOS.
//!
//! Virtual displays belong to WindowServer and temporary main-display changes revert on exit.
//! An unplug queued while the output is asleep is processed at the next wake. Only the sound output
//! a stream muted outlives the host; its own journal says which (`audio_route` in the I/O crate).

use anyhow::{Context, Result};
use butterpollo_media_policy::topology::Position;
use std::{
    fs::{File, TryLockError},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    sync::Mutex,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
pub struct RecoveryHooks {
    pub limiter: fn(&Path) -> Result<()>,
    pub audio: fn(&Path) -> Result<()>,
    pub microphone: fn(&Path) -> Result<()>,
}

/// How long a host that is just ending gets to give its profile up.
const HANDOVER: Duration = Duration::from_secs(10);
/// Held for this host's life, so a second host with this profile cannot undo what its streams did.
static OWNER: Mutex<Option<File>> = Mutex::new(None);

/// Makes this process the profile's only host, or fails. For the host's start, before it reads the
/// profile.
pub fn own(directory: &Path) -> Result<()> {
    let mut owner = crate::lock(&OWNER);
    if owner.is_none() {
        *owner = Some(lock(directory, HANDOVER).with_context(|| {
            format!("Rubylight can't use the profile in {}", directory.display())
        })?);
    }
    Ok(())
}

fn lock(directory: &Path, wait: Duration) -> Result<File> {
    std::fs::create_dir_all(directory)?;
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(directory.join("host.lock"))?;
    let until = Instant::now() + wait;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(lock),
            Err(TryLockError::Error(error)) => return Err(error.into()),
            Err(TryLockError::WouldBlock) if Instant::now() >= until => {
                anyhow::bail!("another Rubylight host is using it")
            }
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(50)),
        }
    }
}

/// Puts back what an earlier host left; what fails is answered, and tried again later.
pub fn initialize_with(directory: &Path, hooks: RecoveryHooks) -> Result<Option<anyhow::Error>> {
    Ok((hooks.audio)(directory).err())
}

pub fn has_pending() -> bool {
    false
}

pub fn recover_pending() -> Result<bool> {
    Ok(false)
}

pub fn wait_and_recover_with(_pid: u32, _directory: &Path, _hooks: RecoveryHooks) -> Result<()> {
    Ok(())
}

pub fn reset() -> Result<()> {
    Ok(())
}

pub fn release(_id: &str) -> Result<()> {
    Ok(())
}

pub fn position(_id: &str, _output: &str, _before: Position, _applied: Position) -> Result<()> {
    Ok(())
}

pub fn release_position(_id: &str) -> Result<()> {
    Ok(())
}

pub fn external(_pending: bool) -> Result<()> {
    Ok(())
}

pub fn audio(_pending: bool) -> Result<()> {
    Ok(())
}

pub fn microphone(_pending: bool) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_profile_has_one_host_at_a_time() {
        let directory = std::env::temp_dir().join(format!("rl-owner-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let first = lock(&directory, Duration::ZERO).unwrap();
        let refused = lock(&directory, Duration::from_millis(60)).unwrap_err();
        assert!(refused.to_string().contains("another Rubylight host"));
        drop(first);
        lock(&directory, Duration::ZERO).unwrap();
        // Never through a link, and never on without the lock.
        std::fs::remove_file(directory.join("host.lock")).unwrap();
        std::os::unix::fs::symlink("elsewhere", directory.join("host.lock")).unwrap();
        assert!(lock(&directory, Duration::ZERO).is_err());
        std::fs::remove_dir_all(directory).unwrap();
    }
}
