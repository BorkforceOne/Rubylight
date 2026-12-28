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

// A missing file is normal during a first save. A directory, symlink or
// unreadable file in its place means the inventory is not safe to extend.
pub(super) fn record_exists(path: &Path) -> Result<bool, &'static str> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        _ => Err(messages::SAVE),
    }
}

// Neither a failed read nor a link in place of a directory proves removal.
pub(super) fn records_absent(dir: &Path) -> bool {
    match dir.symlink_metadata() {
        Err(error) => error.kind() == io::ErrorKind::NotFound,
        Ok(meta) => {
            meta.is_dir()
                && ["profile.json", "removing.json"]
                    .iter()
                    .all(|name| matches!(record_exists(&dir.join(name)), Ok(false)))
        }
    }
}

struct Record {
    provider: String,
    network: String,
    routes: bool,
}

fn read_record(path: &Path, id: &str) -> Result<Option<Record>, &'static str> {
    if !record_exists(path)? {
        return Ok(None);
    }
    let bytes = fs::read(path).map_err(|_| messages::SAVE)?;
    let data: Value = serde_json::from_slice(&bytes).map_err(|_| messages::SAVE)?;
    let provider = data["provider"].as_str().ok_or(messages::SAVE)?;
    let network = data["network"].as_str().ok_or(messages::SAVE)?;
    if selector(provider, network) != id || validate(provider, network).is_err() {
        return Err(messages::SAVE);
    }
    Ok(Some(Record {
        provider: provider.into(),
        network: network.into(),
        routes: data["acceptRoutes"] == true,
    }))
}

// Check both names before a rename or a deletion. Never let a stale in-memory
// row replace an unknown marker or remove a different record.
pub(super) fn verified(dir: &Path, id: &str, removing: bool) -> bool {
    let (present, absent) = if removing {
        ("removing.json", "profile.json")
    } else {
        ("profile.json", "removing.json")
    };
    matches!(record_exists(&dir.join(absent)), Ok(false))
        && matches!(read_record(&dir.join(present), id), Ok(Some(_)))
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
            Ok(_inventory) => self.restore().map(|_| ()),
            // A suspended writer must not stall startup or the host runtime.
            Err(messages::IN_USE) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    // Settings poll for status. Keep the last snapshot while another process
    // is saving a membership or the shutdown thread is finishing a removal.
    pub(super) fn refresh_if_idle(&'static self) {
        if let Ok(_edit) = self.edits.try_lock()
            && self.refresh().is_ok()
        {
            self.reconcile();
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
    // Return whether every record was understood. Refresh can use a partial
    // snapshot, but adding a membership requires a complete one.
    pub(super) fn restore(&self) -> Result<bool, String> {
        // Keep live workers and draining identities. Reread everything we
        // could not own, since another process may have removed it meanwhile.
        let mut complete = true;
        let mut next = self.profiles.lock().unwrap().clone();
        next.retain(|p| p.check_lease().is_ok() && !self.finish_pending(p));
        let owned = next.len();
        for entry in fs::read_dir(&self.root).map_err(|_| messages::DIRECTORY)? {
            let Ok(entry) = entry else {
                complete = false;
                continue;
            };
            let name = entry.file_name();
            let Some(id) = name.to_str() else {
                continue;
            };
            if id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
                continue;
            }
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                complete = false;
                continue;
            }
            let dir = entry.path();
            let saved = read_record(&dir.join("profile.json"), id);
            let marker = read_record(&dir.join("removing.json"), id);
            let record = match (saved, marker) {
                (Ok(None), Ok(None)) => continue,
                (Ok(Some(r)), Ok(None)) | (Ok(None), Ok(Some(r))) => r,
                // Show whichever row is readable, but prepare will refuse
                // to open the identity with both names present.
                (Ok(Some(r)), _) | (_, Ok(Some(r))) => {
                    complete = false;
                    r
                }
                _ => {
                    complete = false;
                    continue;
                }
            };
            if next.iter().any(|p| p.id == id) {
                continue;
            }
            match open_profile(
                self,
                &record.provider,
                &record.network,
                record.routes,
                false,
            ) {
                Ok(p) if self.finish_pending(&p) => (),
                Ok(p) => next.push(p),
                Err(_) => complete = false,
            }
        }
        // An incomplete scan can miss a busy record. Check each missing
        // identity separately so a broken neighbor cannot keep it alive.
        if !complete {
            let previous = self.profiles.lock().unwrap().clone();
            for p in previous {
                if p._lease.is_none()
                    && !next.iter().any(|row| row.id == p.id)
                    && !records_absent(&self.root.join(&p.id))
                {
                    next.push(p);
                }
            }
        }
        // Old writers could exceed the limit. Keep the existing workers first
        // and give newly discovered records a stable order across restarts.
        if next.len() > LIMIT {
            next[owned..].sort_unstable_by(|a, b| a.id.cmp(&b.id));
        }
        // Never start a worker before we know the entire saved inventory.
        *self.profiles.lock().unwrap() = next;
        Ok(complete)
    }
}
