//! One mute owner across all profiles of this login. The helper inherits the same
//! open file description, so a new host cannot intervene between a kill and recovery.
use super::{CoreAudio, JOURNAL, Mute};
use anyhow::{Context, Result, ensure};
use std::{
    fs::File,
    io::{Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::{
            fs::{MetadataExt, OpenOptionsExt},
            net::UnixStream,
            process::CommandExt,
        },
    },
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

fn open(directory: &Path) -> Result<File> {
    Ok(File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(directory.join("audio.lock"))?)
}

pub(super) fn exclusive(directory: &Path) -> Result<File> {
    let file = open(directory)?;
    file.try_lock()
        .context("another Rubylight host is using this Mac's sound output")?;
    Ok(file)
}

pub(super) fn lock() -> Result<File> {
    exclusive(&crate::runtime_dir()?)
}

pub(super) struct Guard {
    _lock: File,
    helper: Child,
    connection: UnixStream,
}

impl Guard {
    pub(super) fn start(profile: &Path) -> Result<Self> {
        let mut command = Command::new(std::env::current_exe()?);
        command
            .arg("--watch-mac-audio")
            .arg(profile.canonicalize()?);
        Self::run(lock()?, command)
    }

    pub(super) fn run(lock: File, mut command: Command) -> Result<Self> {
        let (connection, other) = UnixStream::pair()?;
        connection.set_read_timeout(Some(Duration::from_secs(3)))?;
        let helper = command
            .stdin(Stdio::from(OwnedFd::from(other)))
            // Duplicate the lock rather than reopening it under another PID.
            .stdout(Stdio::from(lock.try_clone()?))
            .process_group(0)
            .spawn()
            .context("starting the sound recovery helper")?;
        let mut guard = Self {
            _lock: lock,
            helper,
            connection,
        };
        let mut ready = [0];
        guard
            .connection
            .read_exact(&mut ready)
            .context("sound recovery helper did not answer")?;
        ensure!(ready == [1], "sound recovery helper was not ready");
        Ok(guard)
    }

    pub(super) fn check(&mut self) -> Result<()> {
        ensure!(
            self.helper.try_wait()?.is_none(),
            "sound recovery helper stopped"
        );
        Ok(())
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        // The parent already ran release. An abnormal exit instead closes the socket
        // without this byte. Reap without blocking the audio worker on a stuck child.
        let _ = self.connection.write_all(&[1]);
        let until = Instant::now() + Duration::from_secs(1);
        while let Ok(None) = self.helper.try_wait() {
            if Instant::now() >= until {
                let _ = self.helper.kill();
                let _ = self.helper.wait();
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn supervise(mut channel: UnixStream, restore: impl FnOnce() -> Result<()>) -> Result<()> {
    channel.write_all(&[1])?;
    let mut done = [0];
    if channel.read_exact(&mut done).is_err() || done != [1] {
        restore()?;
    }
    Ok(())
}

/// Hidden host entry point. Never run a server, load settings or prompt for permissions.
pub fn watch_mac_audio(profile: &Path) -> Result<()> {
    let lock = File::from(std::io::stdout().as_fd().try_clone_to_owned()?);
    let own = lock.metadata()?;
    let expected = open(&crate::runtime_dir()?)?.metadata()?;
    ensure!(
        (own.dev(), own.ino()) == (expected.dev(), expected.ino()),
        "missing sound lease"
    );
    lock.try_lock()?;
    let channel = UnixStream::from(std::io::stdin().as_fd().try_clone_to_owned()?);
    supervise(channel, || {
        // Give Core Audio time to publish a change that was in flight at host death.
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let result = Mute::release(profile, &CoreAudio);
            if Instant::now() >= until || (result.is_ok() && !profile.join(JOURNAL).try_exists()?) {
                return result;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_lease_across_profiles_until_both_copies_close() -> Result<()> {
        let login = tempfile::tempdir()?;
        for parent_first in [true, false] {
            let host = exclusive(login.path())?;
            let helper = host.try_clone()?;
            assert!(exclusive(login.path()).is_err());
            let (first, last) = if parent_first {
                (host, helper)
            } else {
                (helper, host)
            };
            drop(first);
            assert!(exclusive(login.path()).is_err());
            drop(last);
            exclusive(login.path())?;
        }
        Ok(())
    }

    #[test]
    fn only_a_host_that_did_not_finish_needs_restoration() -> Result<()> {
        for normal in [true, false] {
            let (mut owner, helper) = UnixStream::pair()?;
            let worker = std::thread::spawn(move || {
                let mut restored = false;
                supervise(helper, || {
                    restored = true;
                    Ok(())
                })
                .unwrap();
                restored
            });
            owner.read_exact(&mut [0])?;
            if normal {
                owner.write_all(&[1])?
            }
            drop(owner);
            assert_eq!(worker.join().unwrap(), !normal);
        }
        Ok(())
    }
}
