//! Keep profile edits responsive while an SDK drains or flushes its identity.

use super::*;
use io::Write as _;

pub(super) fn lock_file(root: &Path, id: &str) -> Result<fs::File, &'static str> {
    // Keep the lock outside the directory being deleted. Never unlink the lock
    // while a second instance might already have opened the same file.
    fs::File::options()
        .create(true)
        .read(true) // Windows cannot lock an append-only handle.
        .append(true)
        .open(root.join(format!("{id}.lock")))
        .map_err(|_| messages::LOCK)
}

pub(super) fn lease(root: &Path, id: &str) -> Result<fs::File, &'static str> {
    let file = lock_file(root, id)?;
    file.try_lock().map_err(|_| messages::IN_USE)?;
    Ok(file)
}

// A network selector stays the same when its local identity is replaced.
// Bind a fresh random token to both sides while preparing a live membership.
// Never issue a new token to a node found under a removal marker.
const OWNER: &str = ".rubylight-node";
const PREFIX: &str = "rubylight-node-v1-";

fn node_token(dir: &Path) -> io::Result<Option<String>> {
    let path = dir.join(OWNER);
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    if !meta.is_file() || meta.len() != (PREFIX.len() + 32) as u64 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let token = fs::read_to_string(path)?;
    if !token
        .strip_prefix(PREFIX)
        .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some(token))
}

fn fresh_token() -> String {
    format!("{PREFIX}{:032x}", u128::from_ne_bytes(crypto::random()))
}

// A successful Keychain restore can reconstruct a node after tvOS discarded
// just the inner link. Only the Keychain can authorize a nonempty new cache.
#[cfg(any(target_os = "tvos", test))]
pub(super) fn bind_cache(dir: &Path) -> io::Result<()> {
    if node_token(&dir.join("node"))?.is_none() && node_token(dir)?.is_some() {
        fs::remove_file(dir.join(OWNER))?;
    }
    bind_node(dir, false)
}

pub(super) fn bind_node(dir: &Path, new: bool) -> io::Result<()> {
    let node = dir.join("node");
    if new {
        // An interrupted first save can leave our link, but enrollment must
        // never adopt a pre-existing, untracked provider identity.
        for entry in fs::read_dir(&node)? {
            if entry?.file_name() != OWNER {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
        }
    }
    let inside = node_token(&node)?;
    if let Some(token) = node_token(dir)? {
        if inside.as_ref() == Some(&token) {
            return Ok(());
        }
        if !new || inside.is_some() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // A previous deletion left only our outer link. The fresh
        // enrollment check above established that the node is empty.
        fs::remove_file(dir.join(OWNER))?;
    }
    let witness = node.join(OWNER);
    if inside.is_none() {
        publish_new(dir, &witness, |file| {
            file.write_all(fresh_token().as_bytes())
        })?;
    }
    fs::hard_link(witness, dir.join(OWNER))
}

// A backup can contain identical copies of both files. A write through the
// outer name must also appear inside the node before we can erase its data.
fn verify_link(dir: &Path, node: &Path) -> io::Result<()> {
    let token = fresh_token();
    fs::File::options()
        .write(true)
        .open(dir.join(OWNER))?
        .write_all(token.as_bytes())?;
    if node_token(node)?.as_ref() != Some(&token) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

// Keep the proof until every provider entry is gone. A locked SDK file
// must leave enough evidence to retry safely after a restart.
fn clear_bound_node(node: &Path) -> io::Result<()> {
    for entry in fs::read_dir(node)? {
        let entry = entry?;
        if entry.file_name() == OWNER {
            continue;
        }
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    fs::remove_file(node.join(OWNER))?;
    fs::remove_dir(node)
}

fn erase_files(dir: &Path, marker: Option<PathBuf>) -> io::Result<()> {
    match dir.symlink_metadata() {
        Err(e) if marker.is_none() && e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Ok(meta) if meta.is_dir() => (),
        _ => return Err(io::ErrorKind::InvalidData.into()),
    }
    let node = dir.join("node");
    let token = node_token(dir)?;
    match node.symlink_metadata() {
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Ok(meta) if meta.is_dir() => {
            if token.is_some() && node_token(&node)? == token {
                verify_link(dir, &node)?;
                clear_bound_node(&node)?;
            } else {
                // Older pending removals have no ownership evidence. They
                // can finish if the directory is already empty or absent.
                fs::remove_dir(&node)?;
            }
        }
        _ => return Err(io::ErrorKind::InvalidData.into()),
    }
    if token.is_some() {
        fs::remove_file(dir.join(OWNER))?;
    }
    // The parent can contain custom roots or unrelated restored files.
    // On tvOS even profile.json and removing.json are unrelated to our store.
    if let Some(marker) = marker {
        fs::remove_file(marker)?;
    }
    let _ = fs::remove_dir(dir);
    Ok(())
}

impl Profile {
    fn can_start(&self) -> bool {
        self._lease.is_some()
            && !self.config.stop.load(Ordering::Acquire)
            && !self.removing.load(Ordering::Acquire)
    }

    // A profile restored without its lease only reports why it is unavailable.
    pub(super) fn check_lease(&self) -> Result<(), &'static str> {
        if self._lease.is_some() {
            return Ok(());
        }
        Err(match *self.status.lock().unwrap() {
            Status::Error(reason) => reason,
            _ => messages::IN_USE,
        })
    }

    pub(super) fn display_status(&self) -> Status {
        if self.config.stop.load(Ordering::Acquire) {
            return Status::Error(messages::STOPPING);
        }
        self.status.lock().unwrap().clone()
    }
}

// An older build could save competing networks. Show all the rows, reserve
// no worker slots for conflicting ZeroTier nodes, and never pick one to run.
fn activation_error(list: &[Arc<Profile>], p: &Profile) -> Option<&'static str> {
    let conflict = list
        .iter()
        .filter(|row| row.provider == "zerotier")
        .nth(1)
        .is_some();
    if conflict && p.provider == "zerotier" {
        return Some(messages::ZEROTIER_LIMIT);
    }
    if list.len() > LIMIT
        && !list
            .iter()
            .filter(|row| !conflict || row.provider != "zerotier")
            .take(LIMIT)
            .any(|row| row.id == p.id)
    {
        return Some(messages::LIMIT);
    }
    None
}

impl Registry {
    pub(super) fn set_enabled(&'static self, enabled: bool) {
        #[cfg(not(target_os = "tvos"))]
        if self.enabled.load(Ordering::Acquire) == enabled {
            if enabled {
                self.refresh_if_idle();
            }
            return;
        }
        let _edit = self.edits.lock().unwrap();
        if self.enabled.load(Ordering::Acquire) == enabled {
            return;
        }
        #[cfg(not(target_os = "tvos"))]
        if enabled {
            let _ = self.refresh();
        }
        self.enabled.store(enabled, Ordering::Release);
        let list = self.profiles.lock().unwrap().clone();
        for p in list {
            if enabled {
                self.resume(&p);
            } else if p.check_lease().is_ok() {
                self.stop(&p);
            }
        }
    }

    // Called under edits after publishing a new snapshot. Leave healthy,
    // connecting and failed workers alone unless they have lost eligibility.
    #[cfg(not(target_os = "tvos"))]
    pub(super) fn reconcile(&'static self) {
        if !self.enabled.load(Ordering::Acquire) {
            return;
        }
        let list = self.profiles.lock().unwrap().clone();
        for p in &list {
            if !p.can_start() {
                continue;
            }
            if matches!(
                *p.status.lock().unwrap(),
                Status::Error(messages::OFF | messages::ZEROTIER_LIMIT | messages::LIMIT)
            ) {
                self.resume(p);
            } else if activation_error(&list, p).is_some() {
                self.stop(p);
            }
        }
    }

    // All transitions are serialized by edits. A retiring worker owns the
    // profile until its final callback, even across a quick off/on toggle.
    pub(super) fn resume(&self, p: &Arc<Profile>) {
        if !p.can_start() {
            return;
        }
        if !self.enabled.load(Ordering::Acquire) {
            *p.status.lock().unwrap() = Status::Error(messages::OFF);
            return;
        }
        if let Some(reason) = activation_error(&self.profiles.lock().unwrap(), p) {
            *p.status.lock().unwrap() = Status::Error(reason);
            return;
        }
        if !installed(&p.provider, &p.config.library) {
            *p.status.lock().unwrap() = Status::Error(messages::COMPONENT);
            return;
        }
        #[cfg(test)]
        if FAKE_PROVIDERS.get().is_some() {
            *p.status.lock().unwrap() = Status::ApprovalPending;
            return;
        }
        let worker = p.clone();
        *p.status.lock().unwrap() = Status::Connecting;
        match thread::Builder::new()
            .name(format!("{} membership", p.provider))
            .spawn(move || worker.run())
        {
            Ok(handle) => *p.worker.lock().unwrap() = Some(handle),
            Err(_) => *p.status.lock().unwrap() = Status::Error(messages::START),
        }
    }

    fn stop(&'static self, p: &Arc<Profile>) {
        if p.config.stop.swap(true, Ordering::AcqRel) {
            return;
        }
        if p.worker.lock().unwrap().is_none() {
            self.finish(p);
            return;
        }
        let profile = p.clone();
        // Never join an SDK worker on a settings, web or transport thread.
        let result = thread::Builder::new()
            .name("network shutdown".into())
            .spawn(move || {
                let worker = profile.worker.lock().unwrap().take().unwrap();
                if worker.join().is_err() {
                    // A failed worker cannot certify that state is idle. Leave the
                    // removal marker for the next process start.
                    return;
                }
                if profile.provider == "zerotier" {
                    zerotier::wait_idle();
                }
                #[cfg(target_os = "tvos")]
                self.after_join(&profile, || keychain::snapshot(&profile, true));
                #[cfg(not(target_os = "tvos"))]
                {
                    let _edit = self.edits.lock().unwrap();
                    self.finish(&profile);
                }
            });
        if result.is_err() {
            // Keep the stop request and identity in place until process exit.
            *p.status.lock().unwrap() = Status::Error(messages::RESTART);
        }
    }

    // Retry once on the shutdown thread without holding the registry lock.
    // Removal erases the Keychain entry first, so a late save cannot revive it.
    #[cfg(any(target_os = "tvos", test))]
    fn after_join(&self, p: &Arc<Profile>, mut save: impl FnMut() -> Result<(), &'static str>) {
        let saved = save().or_else(|_| {
            thread::sleep(Duration::from_millis(100));
            save()
        });
        let _edit = self.edits.lock().unwrap();
        // Re-read the current preference and removal flag. When re-enabled,
        // the new worker retries persistence from its still-live cache.
        self.finish(p);
        if let Err(error) = saved
            && !p.removing.load(Ordering::Acquire)
            && !self.enabled.load(Ordering::Acquire)
        {
            *p.status.lock().unwrap() = Status::Error(error);
        }
    }

    pub(super) fn finish(&self, p: &Arc<Profile>) {
        p.config.stop.store(false, Ordering::Release);
        if p.removing.load(Ordering::Acquire) {
            #[cfg(not(target_os = "tvos"))]
            let Ok(_inventory) = self.lock_inventory(Duration::ZERO) else {
                *p.status.lock().unwrap() = Status::Error(messages::PENDING);
                return;
            };
            if self.erase_identity(p) {
                self.profiles
                    .lock()
                    .unwrap()
                    .retain(|other| !Arc::ptr_eq(other, p));
            }
        } else {
            self.resume(p);
        }
    }

    pub(super) fn erase_identity(&self, p: &Profile) -> bool {
        debug_assert!(p.check_lease().is_ok() && p.removing.load(Ordering::Acquire));
        let dir = self.root.join(&p.id);
        #[cfg(not(target_os = "tvos"))]
        if !inventory::verified(&dir, &p.id, true) {
            // A previous deletion can unlink the marker before failing to
            // remove its parent. Without a marker, only unlink an empty
            // directory after confirming the identity is already gone.
            if inventory::records_absent(&dir)
                && p.config
                    .state
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            {
                let _ = fs::remove_dir(&dir);
                return true;
            }
            *p.status.lock().unwrap() = Status::Error(messages::FORGET);
            return false;
        }
        let marker = (!cfg!(target_os = "tvos")).then(|| dir.join("removing.json"));
        if erase_files(&dir, marker).is_err() {
            *p.status.lock().unwrap() = Status::Error(messages::FORGET);
            return false;
        }
        true
    }

    pub(super) fn remove(&'static self, id: &str, timeout: Duration) -> Result<(), String> {
        let profile = {
            #[cfg(not(target_os = "tvos"))]
            let inventory = self.lock_inventory(inventory::EDIT_WAIT)?;
            let _edit = self.edits.lock().unwrap();
            let p = self
                .profiles
                .lock()
                .unwrap()
                .iter()
                .find(|p| p.id == id)
                .cloned()
                .ok_or(messages::UNKNOWN)?;
            p.check_lease()?;
            if !p.removing.load(Ordering::Acquire) {
                #[cfg(target_os = "tvos")]
                keychain::get()?.erase(id)?;
                #[cfg(not(target_os = "tvos"))]
                {
                    let dir = self.root.join(id);
                    if !inventory::verified(&dir, id, false) {
                        return Err(messages::REMOVE.into());
                    }
                    fs::rename(dir.join("profile.json"), dir.join("removing.json"))
                        .map_err(|_| messages::REMOVE)?;
                }
                p.removing.store(true, Ordering::Release);
            }
            #[cfg(not(target_os = "tvos"))]
            drop(inventory);
            self.stop(&p);
            p
        };
        let deadline = Instant::now() + timeout;
        while self
            .profiles
            .lock()
            .unwrap()
            .iter()
            .any(|p| Arc::ptr_eq(p, &profile))
        {
            if matches!(profile.display_status(), Status::Error(messages::FORGET)) {
                return Err(messages::FORGET.into());
            }
            if Instant::now() >= deadline {
                return Err(messages::PENDING.into());
            }
            thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn fixture() -> (&'static Registry, Arc<Profile>) {
        let root = std::env::temp_dir().join(format!(
            "network-test-{:x}",
            u64::from_ne_bytes(crypto::random())
        ));
        let id = selector("tailscale", "");
        let dir = root.join(&id);
        let state = dir.join("node");
        private_dir(&state).unwrap();
        bind_node(&dir, false).unwrap();
        fs::write(
            dir.join("profile.json"),
            r#"{"provider":"tailscale","network":""}"#,
        )
        .unwrap();
        fs::write(state.join("identity"), "fixture").unwrap();
        let p = Arc::new(Profile {
            id: id.clone(),
            provider: "tailscale".into(),
            config: Config {
                network: String::new(),
                state,
                library: root.join("missing.dll"),
                port: PORT,
                planet: None,
                accept_routes: false,
                stop: Arc::new(AtomicBool::new(false)),
            },
            socket: RwLock::new(None),
            routes: routing::Routes::new(),
            status: Mutex::new(Status::Connecting),
            removing: AtomicBool::new(false),
            _lease: Some(lease(&root, &id).unwrap()),
            worker: Mutex::new(None),
        });
        let reg = Box::leak(Box::new(Registry {
            host: true,
            enabled: AtomicBool::new(false),
            root,
            edits: Mutex::new(()),
            profiles: Mutex::new(vec![p.clone()]),
        }));
        (reg, p)
    }

    #[test]
    fn keychain_cache_removal_ignores_disk_profiles_and_handles_eviction() {
        let (reg, p) = fixture();
        let dir = reg.root.join(&p.id);
        let state = dir.join("node");
        let files = ["planet", "removing.json", "profile.json", "restored/note"];
        fs::create_dir(dir.join("restored")).unwrap();
        for name in files {
            fs::write(dir.join(name), name).unwrap();
        }
        // Simulate tvOS evicting only the node, then a successful Keychain
        // restore before the user explicitly removes the durable membership.
        fs::remove_dir_all(&state).unwrap();
        fs::create_dir(&state).unwrap();
        fs::write(state.join("tailscaled.state"), "restored from Keychain").unwrap();
        bind_cache(&dir).unwrap();
        erase_files(&dir, None).unwrap();
        assert!(!state.exists());
        for name in files {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), name);
        }
        fs::remove_dir_all(&dir).unwrap();
        erase_files(&dir, None).unwrap();
        drop(p);
        fs::remove_dir_all(&reg.root).unwrap();
    }

    #[test]
    fn foreground_during_shutdown_resumes_after_a_transient_snapshot_failure() {
        let (reg, p) = fixture();
        p.config.stop.store(true, Ordering::Release);
        reg.set_enabled(true);
        assert!(p.config.stop.load(Ordering::Acquire));
        let mut writes = 0;
        reg.after_join(&p, || {
            writes += 1;
            if writes == 1 { Err("busy") } else { Ok(()) }
        });
        assert_eq!(writes, 2);
        assert!(!p.config.stop.load(Ordering::Acquire));
        // The fixture has no SDK, so resume reaches the component check.
        assert!(matches!(
            p.display_status(),
            Status::Error("Network component is unavailable")
        ));
        reg.remove(&p.id, Duration::ZERO).unwrap();
        drop(p);
        fs::remove_dir_all(&reg.root).unwrap();
    }

    #[test]
    fn disabled_and_unavailable_memberships_stay_removable_without_loading() {
        let (reg, p) = fixture();
        reg.resume(&p);
        assert!(p.worker.lock().unwrap().is_none());
        assert!(matches!(p.display_status(), Status::Error(messages::OFF)));
        assert!(lease(&reg.root, &p.id).is_err());
        reg.set_enabled(true);
        assert!(p.worker.lock().unwrap().is_none());
        assert!(matches!(
            p.display_status(),
            Status::Error(messages::COMPONENT)
        ));
        assert!(p.config.state.join("identity").is_file());
        reg.remove(&p.id, Duration::ZERO).unwrap();
        assert!(!p.config.state.exists());
        drop(p);
        fs::remove_dir_all(&reg.root).unwrap();
    }

    #[test]
    fn a_stalled_worker_cannot_block_edits_reopen_or_lose_its_identity() {
        let (reg, p) = fixture();
        let (done, wait) = mpsc::channel();
        reg.enabled.store(true, Ordering::Release);
        *p.worker.lock().unwrap() = Some(thread::spawn(move || {
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
        }));
        reg.set_enabled(false);
        reg.set_enabled(true);
        let start = Instant::now();
        let error = reg.remove(&p.id, Duration::from_millis(30)).unwrap_err();
        assert!(error.contains("pending"));
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(reg.edits.try_lock().is_ok());
        assert!(p.config.stop.load(Ordering::Acquire));
        assert!(p.config.state.join("identity").is_file());
        let dir = reg.root.join(&p.id);
        assert!(!dir.join("profile.json").exists());
        assert!(dir.join("removing.json").is_file());
        done.send(()).unwrap();
        while !reg.profiles.lock().unwrap().is_empty() {
            assert!(start.elapsed() < Duration::from_secs(4));
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!dir.exists());
        drop(p);
        fs::remove_dir_all(&reg.root).unwrap();
    }
}
