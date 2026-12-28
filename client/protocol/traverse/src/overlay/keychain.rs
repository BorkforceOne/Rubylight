//! tvOS may discard the entire caches directory. One device-only Keychain item
//! commits the membership index and the providers' identities together.

use super::*;
use serde_json::Map;

const KEY: &str = "networks.v1";
const READ: &str = "Cannot read networks";
const SAVE: &str = messages::SAVE;
const REMOVE: &str = messages::REMOVE;
type Index = Map<String, Value>;
type Write = dyn Fn(&str, &[u8]) -> bool + Send + Sync;

pub(super) struct Store {
    index: Mutex<Index>,
    write: Box<Write>,
}

#[cfg(target_os = "tvos")]
static STORE: OnceLock<Result<Store, &'static str>> = OnceLock::new();

/// Register the device-only Keychain bridge before initializing private networks.
#[cfg(target_os = "tvos")]
pub fn register_keychain(
    read: fn(&str) -> io::Result<Option<Vec<u8>>>,
    write: fn(&str, &[u8]) -> bool,
) {
    STORE.get_or_init(|| Store::load(read, write));
}

#[cfg(target_os = "tvos")]
pub(super) fn get() -> Result<&'static Store, &'static str> {
    STORE.get().ok_or(READ)?.as_ref().map_err(|e| *e)
}

#[cfg(target_os = "tvos")]
pub(super) fn snapshot(p: &Profile, stopping: bool) -> Result<(), &'static str> {
    get()?.snapshot(&p.id, &p.config.state, stopping)
}

// tsnet uses a JSON FileStore. libzt writes the printable private identity.
// Never back up roots, peers, logs or other SDK caches.
fn filename(provider: &str) -> &'static str {
    match provider {
        "tailscale" => "tailscaled.state",
        "zerotier" => "identity.secret",
        _ => unreachable!(),
    }
}

fn valid(provider: &str, data: &str) -> bool {
    if provider == "tailscale" {
        // FileStore contains base64 values. Do not replace an enrolled
        // machine with an empty store or one containing preferences only.
        return serde_json::from_str::<Index>(data).is_ok_and(|values| {
            values.values().all(Value::is_string)
                && ["_machinekey", "_machinekeyset"].iter().any(|key| {
                    values.get(*key).and_then(Value::as_str).is_some_and(|s| {
                        s.len() >= 88
                            && s.len() % 4 == 0
                            && s.bytes().all(|b| {
                                b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')
                            })
                    })
                })
        });
    }
    let parts: Vec<_> = data.split(':').collect();
    matches!(parts.as_slice(), [id, "0", public, secret]
        if id.len() == 10 && public.len() == 128 && secret.len() == 128 && [id, public, secret].iter().all(|s|
            !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit())))
}

// Both SDKs may publish a prompt only once. Retry a transient Keychain
// failure on the membership worker before acknowledging that prompt.
pub(super) fn save_prompt(
    save: impl Fn() -> Result<(), &'static str>,
    mut retry: impl FnMut(&'static str) -> bool,
) -> bool {
    while let Err(error) = save() {
        if !retry(error) {
            return false;
        }
    }
    true
}

impl Store {
    fn load(
        read: impl FnOnce(&str) -> io::Result<Option<Vec<u8>>>,
        write: impl Fn(&str, &[u8]) -> bool + Send + Sync + 'static,
    ) -> Result<Self, &'static str> {
        let index: Index = match read(KEY).map_err(|_| READ)? {
            Some(data) => serde_json::from_slice(&data).map_err(|_| READ)?,
            None => Index::new(),
        };
        for (id, entry) in &index {
            let provider = entry["provider"].as_str().ok_or(READ)?;
            let network = entry["network"].as_str().ok_or(READ)?;
            if validate(provider, network).as_deref() != Ok(network)
                || *id != selector(provider, network)
                || !entry["acceptRoutes"].is_boolean()
                || !matches!(entry.get("identity"), Some(Value::Null))
                    && !entry["identity"]
                        .as_str()
                        .is_some_and(|s| valid(provider, s))
            {
                return Err(READ);
            }
        }
        Ok(Self {
            index: Mutex::new(index),
            write: Box::new(write),
        })
    }

    pub(super) fn members(&self) -> Vec<(String, String, bool)> {
        self.index
            .lock()
            .unwrap()
            .values()
            .map(|entry| {
                (
                    entry["provider"].as_str().unwrap().to_owned(),
                    entry["network"].as_str().unwrap().to_owned(),
                    entry["acceptRoutes"] == true,
                )
            })
            .collect()
    }

    fn commit(&self, index: &mut Index, next: Index) -> Result<(), &'static str> {
        let bytes = serde_json::to_vec(&next).map_err(|_| SAVE)?;
        if !(self.write)(KEY, &bytes) {
            return Err(SAVE);
        }
        *index = next;
        Ok(())
    }

    // Only called under the profile lease. A previous removal may have been
    // interrupted after deleting the Keychain entry but before SDK shutdown.
    pub(super) fn prepare(
        &self,
        dir: &Path,
        id: &str,
        new: Option<Value>,
    ) -> Result<(), &'static str> {
        let mut index = self.index.lock().unwrap();
        if new.is_some() {
            if index.contains_key(id) {
                return Err(messages::DUPLICATE);
            }
            // An absent Keychain entry does not prove a restored cache is ours.
            lifecycle::reset_cache(dir).map_err(|_| SAVE)?;
        }
        private_dir(dir).map_err(|_| SAVE)?;
        let state = dir.join("node");
        private_dir(&state).map_err(|_| SAVE)?;
        if let Some(mut profile) = new {
            // Bind the empty node before publishing so a failed Keychain
            // write leaves a cache that can be safely retried.
            if state.read_dir().map_err(|_| SAVE)?.next().is_some() {
                return Err(SAVE);
            }
            lifecycle::bind_cache(dir).map_err(|_| SAVE)?;
            profile["identity"] = Value::Null;
            let mut next = index.clone();
            next.insert(id.to_owned(), profile);
            self.commit(&mut index, next)?;
        } else {
            let entry = index.get(id).ok_or(READ)?;
            let file = state.join(filename(entry["provider"].as_str().unwrap()));
            // The Keychain is authoritative. Never promote unverified cache
            // contents during restore. An interrupted enrollment can leave an
            // empty FileStore, so let its SDK start fresh if no snapshot exists.
            if entry["identity"].is_null() {
                match fs::remove_file(&file) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    _ => return Err(READ),
                }
            }
            if let Some(data) = entry["identity"].as_str() {
                let temp = state.join("restoring");
                fs::write(&temp, data)
                    .and_then(|_| fs::rename(temp, file))
                    .map_err(|_| SAVE)?;
            }
        }
        Ok(())
    }

    fn snapshot(&self, id: &str, state: &Path, stopping: bool) -> Result<(), &'static str> {
        let mut index = self.index.lock().unwrap();
        // A late monitor callback must never recreate an erased membership.
        let Some(entry) = index.get(id) else {
            return Ok(());
        };
        let provider = entry["provider"].as_str().unwrap();
        let data = match fs::read_to_string(state.join(filename(provider))) {
            Err(e)
                if stopping
                    && entry["identity"].is_null()
                    && e.kind() == io::ErrorKind::NotFound =>
            {
                return Ok(());
            }
            result => result.map_err(|_| SAVE)?,
        };
        // tsnet creates an empty FileStore before registering its machine.
        // A quick suspend/resume can stop the first worker at this point.
        if stopping
            && entry["identity"].is_null()
            && provider == "tailscale"
            && serde_json::from_str::<Index>(&data).is_ok_and(|map| map.is_empty())
        {
            return Ok(());
        }
        if entry["identity"] == data {
            return Ok(());
        }
        if !valid(provider, &data) {
            return Err(SAVE);
        }
        let mut next = index.clone();
        next[id]["identity"] = Value::String(data);
        self.commit(&mut index, next)
    }

    pub(super) fn erase(&self, id: &str) -> Result<(), &'static str> {
        let mut index = self.index.lock().unwrap();
        let mut next = index.clone();
        next.remove(id);
        self.commit(&mut index, next).map_err(|_| REMOVE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[derive(Default)]
    struct Mock {
        bytes: Mutex<Option<Vec<u8>>>,
        fail: AtomicBool,
    }

    impl Mock {
        fn open(self: &Arc<Self>) -> Store {
            let mock = self.clone();
            Store::load(
                |key| {
                    assert_eq!(key, KEY);
                    Ok(self.bytes.lock().unwrap().clone())
                },
                move |key, data| {
                    assert_eq!(key, KEY);
                    if mock.fail.load(Ordering::Acquire) {
                        return false;
                    }
                    *mock.bytes.lock().unwrap() = Some(data.to_vec());
                    true
                },
            )
            .unwrap()
        }
    }

    fn fixture() -> PathBuf {
        std::env::temp_dir().canonicalize().unwrap().join(format!(
            "network-test-{:x}",
            u64::from_ne_bytes(crypto::random())
        ))
    }

    fn enroll(store: &Store, dir: &Path, provider: &str, network: &str) -> String {
        let id = selector(provider, network);
        let profile = json!({"provider":provider,"network":network,"acceptRoutes":true});
        store.prepare(dir, &id, Some(profile)).unwrap();
        id
    }

    #[test]
    fn restores_only_identities_after_eviction_and_retries_failed_stop() {
        let root = fixture();
        let mock = Arc::new(Mock::default());
        let store = mock.open();
        let ts = root.join("ts");
        let zt = root.join("zt");
        let a = enroll(&store, &ts, "tailscale", "");
        let b = enroll(&store, &zt, "zerotier", "abcd123456781234");
        let state =
            json!({"_machinekey": "Z".repeat(96), "profile-1": "a".repeat(32 * 1024)}).to_string();
        let secret = format!("123456abcd:0:{}:{}", "a".repeat(128), "b".repeat(128));
        fs::write(ts.join("node/tailscaled.state"), &state).unwrap();
        fs::write(zt.join("node/identity.secret"), &secret).unwrap();
        fs::write(zt.join("node/roots"), "unrelated").unwrap();
        store.snapshot(&a, &ts.join("node"), false).unwrap();
        store.snapshot(&b, &zt.join("node"), false).unwrap();
        mock.fail.store(true, Ordering::Release);
        // No write for an unchanged snapshot.
        store.snapshot(&a, &ts.join("node"), false).unwrap();
        let rotated = state.replace("aaaa", "cccc");
        fs::write(ts.join("node/tailscaled.state"), &rotated).unwrap();
        assert_eq!(store.snapshot(&a, &ts.join("node"), true), Err(SAVE));
        assert_eq!(store.erase(&b), Err(REMOVE));
        assert_eq!(mock.open().members().len(), 2);
        mock.fail.store(false, Ordering::Release);
        // A later successful worker snapshot commits the rotation.
        store.snapshot(&a, &ts.join("node"), true).unwrap();
        // A reset cache must never replace a good device identity.
        fs::write(ts.join("node/tailscaled.state"), "{}").unwrap();
        fs::write(zt.join("node/identity.secret"), "a:0:b:c").unwrap();
        let recovering = mock.open();
        recovering.prepare(&ts, &a, None).unwrap();
        recovering.prepare(&zt, &b, None).unwrap();
        assert_eq!(
            fs::read_to_string(ts.join("node/tailscaled.state")).unwrap(),
            rotated
        );
        assert_eq!(
            fs::read_to_string(zt.join("node/identity.secret")).unwrap(),
            secret
        );
        let incomplete = json!({"_machinekey": "A".repeat(96)}).to_string();
        fs::write(ts.join("node/tailscaled.state"), incomplete).unwrap();
        recovering.prepare(&ts, &a, None).unwrap();
        assert_eq!(
            fs::read_to_string(ts.join("node/tailscaled.state")).unwrap(),
            rotated
        );
        fs::remove_dir_all(&root).unwrap();
        let restored = mock.open();
        restored.prepare(&ts, &a, None).unwrap();
        restored.prepare(&zt, &b, None).unwrap();
        assert_eq!(
            fs::read_to_string(ts.join("node/tailscaled.state")).unwrap(),
            rotated
        );
        assert_eq!(
            fs::read_to_string(zt.join("node/identity.secret")).unwrap(),
            secret
        );
        assert!(!zt.join("node/roots").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn removal_wins_against_concurrent_and_late_snapshots() {
        let dir = fixture();
        let mock = Arc::new(Mock::default());
        let store = mock.open();
        let id = enroll(&store, &dir, "tailscale", "");
        let state = dir.join("node");
        store.snapshot(&id, &state, true).unwrap();
        fs::write(state.join("tailscaled.state"), "{}").unwrap();
        // Shutdown must allow the foreground callback to restart this profile.
        store.snapshot(&id, &state, true).unwrap();
        mock.open().prepare(&dir, &id, None).unwrap();
        assert!(!state.join("tailscaled.state").exists());
        fs::write(
            state.join("tailscaled.state"),
            json!({"_machinekey": "Z".repeat(96)}).to_string(),
        )
        .unwrap();
        // A temporary Keychain error must not consume the sign-in prompt.
        mock.fail.store(true, Ordering::Release);
        let mut retries = 0;
        assert!(save_prompt(
            || store.snapshot(&id, &state, false),
            |_| {
                retries += 1;
                mock.fail.store(false, Ordering::Release);
                true
            }
        ));
        assert_eq!(retries, 1);
        assert!(!save_prompt(|| Err(SAVE), |_| false));
        let start = Barrier::new(2);
        thread::scope(|scope| {
            scope.spawn(|| {
                start.wait();
                store.snapshot(&id, &state, false).unwrap();
            });
            start.wait();
            store.erase(&id).unwrap();
        });
        store.snapshot(&id, &state, true).unwrap();
        let restored = mock.open();
        assert!(restored.members().is_empty());
        // Crash before cache deletion, then explicit reenrollment.
        enroll(&restored, &dir, "tailscale", "");
        assert!(!state.join("tailscaled.state").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    // Before the SDK starts, the ownership witness is the only file.
    fn witness(node: &Path) -> PathBuf {
        let mut files = node.read_dir().unwrap();
        let file = files.next().unwrap().unwrap().path();
        assert!(file.is_file() && files.next().is_none());
        file
    }

    #[test]
    fn reenrollment_resets_only_the_node_even_after_a_failed_commit() {
        let dir = fixture();
        let mock = Arc::new(Mock::default());
        let store = mock.open();
        let network = "abcd123456781234";
        let id = enroll(&store, &dir, "zerotier", network);
        let state = dir.join("node");
        let marker = witness(&state);
        let files = ["planet", "removing.json", "profile.json", "restored/note"];
        fs::create_dir(dir.join("restored")).unwrap();
        for name in files {
            fs::write(dir.join(name), name).unwrap();
        }
        // Only the Keychain is authoritative on tvOS, including on restore.
        let profile = json!({"provider":"zerotier","network":network,"acceptRoutes":true});
        fs::write(state.join("identity.secret"), "old").unwrap();
        assert_eq!(
            store.prepare(&dir, &id, Some(profile.clone())),
            Err(messages::DUPLICATE)
        );
        assert!(state.join("identity.secret").exists());
        store.erase(&id).unwrap();
        mock.fail.store(true, Ordering::Release);
        assert_eq!(store.prepare(&dir, &id, Some(profile)), Err(SAVE));
        assert!(mock.open().members().is_empty());
        assert!(!state.join("identity.secret").exists());

        mock.fail.store(false, Ordering::Release);
        fs::write(state.join("identity.public"), "stale").unwrap();
        assert_eq!(enroll(&mock.open(), &dir, "zerotier", network), id);
        assert_eq!(witness(&state), marker);
        let recovered = mock.open();
        recovered.prepare(&dir, &id, None).unwrap();
        assert_eq!(
            recovered.members(),
            [("zerotier".into(), network.into(), true)]
        );
        for name in files {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), name);
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reenrollment_after_restart_never_claims_a_replacement_node() {
        let dir = fixture();
        let mock = Arc::new(Mock::default());
        let store = mock.open();
        let id = enroll(&store, &dir, "tailscale", "");
        store.erase(&id).unwrap();
        // The Keychain deletion survived, but cleanup did not. A restore
        // replaced the node before Nightjar next acquired the profile lease.
        let state = dir.join("node");
        let original = dir.join("original");
        fs::rename(&state, &original).unwrap();
        fs::create_dir(&state).unwrap();
        let restored = state.join("tailscaled.state");
        fs::write(&restored, "restored").unwrap();
        let profile = json!({"provider":"tailscale","network":"","acceptRoutes":false});
        for copied in [false, true] {
            if copied {
                // A backup may restore copies of the original ownership files
                // without preserving the link between them.
                let marker = witness(&original);
                fs::copy(&marker, state.join(marker.file_name().unwrap())).unwrap();
            }
            for fail in [true, false] {
                mock.fail.store(fail, Ordering::Release);
                assert_eq!(
                    mock.open().prepare(&dir, &id, Some(profile.clone())),
                    Err(SAVE)
                );
                assert_eq!(fs::read(&restored).unwrap(), b"restored");
                assert!(mock.open().members().is_empty());
            }
        }

        // After tvOS evicts only the replacement directory, a fresh
        // enrollment can proceed without reviving the original identity.
        fs::remove_dir_all(&state).unwrap();
        assert_eq!(enroll(&mock.open(), &dir, "tailscale", ""), id);
        assert!(!restored.exists());
        assert_eq!(mock.open().members().len(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reenrollment_after_restart_preserves_a_relocated_membership() {
        let root = fixture();
        let mock = Arc::new(Mock::default());
        let store = mock.open();
        let id = selector("tailscale", "");
        let dir = root.join(&id);
        let other = root.join(selector("zerotier", "abcd123456781234"));
        enroll(&store, &dir, "tailscale", "");
        enroll(&store, &other, "zerotier", "abcd123456781234");
        fs::write(other.join("node/identity.secret"), "replacement").unwrap();
        store.erase(&id).unwrap();
        drop(store);

        // A same-volume rename preserves every identifier inside the tree.
        let original = root.join("original");
        fs::rename(&dir, &original).unwrap();
        fs::rename(&other, &dir).unwrap();
        fs::create_dir(&other).unwrap();
        let profile = json!({"provider":"tailscale","network":"","acceptRoutes":true});
        let result = mock.open().prepare(&dir, &id, Some(profile));
        let identity = fs::read(dir.join("node/identity.secret"));
        assert_eq!(result, Err(SAVE));
        assert_eq!(identity.unwrap(), b"replacement");
        assert_eq!(mock.open().members().len(), 1);

        fs::remove_dir(&other).unwrap();
        fs::rename(&dir, &other).unwrap();
        fs::rename(&original, &dir).unwrap();
        assert_eq!(enroll(&mock.open(), &dir, "tailscale", ""), id);
        assert_eq!(mock.open().members().len(), 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unreadable_credentials_never_become_an_empty_index() {
        for result in [
            Err(io::Error::other("locked")),
            Ok(Some(b"{".to_vec())),
            Ok(Some(br#"{"member":{}}"#.to_vec())),
        ] {
            assert!(Store::load(|_| result, |_, _| panic!()).is_err());
        }
    }
}
