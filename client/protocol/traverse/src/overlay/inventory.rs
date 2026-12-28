//! Saved network memberships shared by processes using the same profile.

use super::*;

#[cfg(all(
    test,
    any(target_os = "linux", target_os = "macos", target_os = "windows")
))]
mod tests;

// Only explicit add/remove workers wait briefly for a concurrent editor.
// They do so before taking the process-local edits mutex.
pub(super) const EDIT_WAIT: Duration = Duration::from_millis(100);

pub(super) fn publish_profile(
    dir: &Path,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> io::Result<()> {
    // A crash can strand a scratch file. Never reuse that name or replace
    // an existing record, even one we could not parse.
    let nonce = u64::from_ne_bytes(crypto::random());
    let scratch = dir.join(format!("profile-{nonce:016x}.tmp"));
    let mut file = fs::File::create_new(&scratch)?;
    let written = write(&mut file).and_then(|()| file.sync_all());
    drop(file);
    // A same-directory hard link publishes all bytes in one no-replace step.
    let published = written.and_then(|()| fs::hard_link(&scratch, dir.join("profile.json")));
    let _ = fs::remove_file(scratch);
    published
}

impl Registry {
    pub(super) fn lock_inventory(&self, wait: Duration) -> Result<fs::File, &'static str> {
        private_dir(&self.root).map_err(|_| messages::DIRECTORY)?;
        let file = lifecycle::lock_file(&self.root, "inventory")?;
        let deadline = Instant::now() + wait;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(fs::TryLockError::WouldBlock) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(4));
                }
                Err(fs::TryLockError::WouldBlock) => return Err(messages::IN_USE),
                Err(_) => return Err(messages::LOCK),
            }
        }
    }

    pub(super) fn refresh(&self) -> Result<(), String> {
        if !self.root.try_exists().map_err(|_| messages::DIRECTORY)? {
            return Ok(());
        }
        match self.lock_inventory(Duration::ZERO) {
            Ok(_inventory) => self.restore(),
            // A suspended writer must not stall startup or the host runtime.
            Err(messages::IN_USE) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    // Settings poll for status. Keep the last snapshot while another process
    // is saving a membership or the shutdown thread is finishing a removal.
    pub(super) fn refresh_if_idle(&self) {
        if let Ok(_edit) = self.edits.try_lock() {
            let _ = self.refresh();
        }
    }

    // A shutdown may have finished while another process held the inventory.
    // The stop flag remains set until the SDK worker has actually joined.
    fn finish_pending(&self, p: &Profile) -> bool {
        p.removing.load(Ordering::Acquire)
            && !p.config.stop.load(Ordering::Acquire)
            && self.erase_identity(p)
    }

    // Caller holds the inventory lock through the check and any ensuing save.
    pub(super) fn restore(&self) -> Result<(), String> {
        // Keep live workers and draining identities. Reread everything we
        // could not own, since another process may have removed it meanwhile.
        let mut next = self.profiles.lock().unwrap().clone();
        next.retain(|p| p.check_lease().is_ok() && !self.finish_pending(p));
        let owned = next.len();
        for entry in fs::read_dir(&self.root).map_err(|_| messages::DIRECTORY)? {
            if next.len() == LIMIT {
                break;
            }
            let entry = entry.map_err(|_| messages::DIRECTORY)?;
            if !entry.file_type().map_err(|_| messages::DIRECTORY)?.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let Some(id) = name.to_str() else {
                continue;
            };
            if id.len() != 32 || next.iter().any(|p| p.id == id) {
                continue;
            }
            let dir = entry.path();
            let record = if dir.join("removing.json").is_file() {
                "removing.json"
            } else {
                "profile.json"
            };
            let bytes = match fs::read(dir.join(record)) {
                Ok(bytes) => bytes,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => return Err(messages::DIRECTORY.into()),
            };
            let Ok(data) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            let (Some(provider), Some(network)) =
                (data["provider"].as_str(), data["network"].as_str())
            else {
                continue;
            };
            if id == selector(provider, network)
                && let Ok(p) =
                    open_profile(self, provider, network, data["acceptRoutes"] == true, false)
            {
                // Finish an interrupted removal under both locks before
                // counting slots or deciding which providers can start.
                if self.finish_pending(&p) {
                    continue;
                }
                next.push(p);
            }
        }
        // Publish the full inventory before deciding whether ZeroTier can run.
        *self.profiles.lock().unwrap() = next.clone();
        for (index, p) in next.iter().enumerate() {
            if index >= owned
                || matches!(
                    *p.status.lock().unwrap(),
                    Status::Error(messages::ZEROTIER_LIMIT)
                )
            {
                self.resume(p);
            }
        }
        Ok(())
    }
}
