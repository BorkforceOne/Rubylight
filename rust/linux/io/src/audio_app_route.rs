//! One game's sound on a virtual sink of its own while everything else keeps playing on the PC.
use crate::{
    audio_route::endpoints,
    pw::{self, Node, VirtualSink},
};
use anyhow::Result;
use butterpollo_config::config::Config;
use butterpollo_session::audio_scope::Identity;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};

/// The sink games are moved to when the user names none.
const SINK: &str = "rubylight-game";

/// Where the game's sound reaches the PC ([`AppRoute::plays_elsewhere`]).
#[derive(Debug, Default, PartialEq)]
pub struct OnThePc {
    /// Processes of the game whose sound does.
    pub pids: Vec<u32>,
    /// Whether what plays there may be voice chat only.
    pub maybe_voice: bool,
}

/// The process hasn't opened its sound yet: try again once it has ([`no_sound_yet`]).
#[derive(Debug)]
pub struct NoSoundYet;
impl std::fmt::Display for NoSoundYet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "the game has not opened its sound yet")
    }
}
impl std::error::Error for NoSoundYet {}
/// Whether `error` is [`NoSoundYet`]: the route is tried again later.
pub fn no_sound_yet(error: &anyhow::Error) -> bool {
    error.is::<NoSoundYet>()
}

/// A program with a playback stream open on a device ([`players_on`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Player {
    pub pid: u32,
    /// It plays right now. PipeWire does not say whether that is silence.
    pub sounding: bool,
}
/// The programs with a playback stream open on the device `sink`, without this host. Only the
/// default device is asked about: programs play there unless the host moved them.
pub fn players_on(sink: &str) -> Result<Vec<Player>> {
    if sink.is_empty() {
        return Ok(vec![]);
    }
    let connection = pw::connect()?;
    if connection.default(pw::Default::Sink).as_deref() != Some(sink) {
        return Ok(vec![]);
    }
    let nodes = connection.nodes();
    let routes = shared();
    Ok(nodes
        .iter()
        .filter(|node| node.plays() && !routes.as_ref().is_some_and(|r| r.routed(node)))
        .filter_map(|node| {
            let pid = node.pid.filter(|pid| *pid != std::process::id())?;
            Some(Player {
                pid,
                sounding: node.running,
            })
        })
        .collect())
}

#[derive(Clone, Serialize, Deserialize)]
struct Move {
    before: Option<pw::Target>,
    assigned: String,
}
impl Move {
    fn holds(&self, node: &Node) -> bool {
        node.target
            .as_ref()
            .is_some_and(|target| target.value == self.assigned)
    }
}

struct Shared {
    connection: Arc<pw::Connection>,
    /// A newly created sink can have the same name as a previous lease. Its
    /// allocation identifies the lease and its PipeWire serial identifies the node.
    sink: Arc<str>,
    retry: bool,
    /// The host's own sink; none when the user named one.
    own: Option<VirtualSink>,
    /// Every routed process, once per route.
    owners: Vec<Identity>,
    /// A recycled node number does not grant ownership of the replacement.
    moved: BTreeMap<u64, Move>,
    /// Only a user-provided sink can outlive the host.
    journal: Option<PathBuf>,
    _watch: pw::Watch,
}
static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
/// Programs the host is about to stop, left where they are.
static CLOSING: Mutex<Vec<u32>> = Mutex::new(Vec::new());
fn shared() -> std::sync::MutexGuard<'static, Option<Shared>> {
    SHARED.lock().unwrap_or_else(PoisonError::into_inner)
}

fn identity(pid: u32) -> Identity {
    Identity {
        pid,
        started: crate::process::creation_time(pid),
    }
}
fn streams<'a>(nodes: &'a [Node], owners: &'a [Identity]) -> impl Iterator<Item = &'a Node> {
    nodes.iter().filter(|node| {
        node.plays()
            && node.serial != 0
            && node
                .pid
                .is_some_and(|pid| crate::process::belongs_to(pid, owners))
    })
}

/// PipeWire's data thread cannot wait on routing or spawn work for each graph
/// event. Keep only the latest notification until the current pass completes.
fn watch() -> Result<pw::Watch> {
    let (wake, events) = std::sync::mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("game-audio".into())
        .spawn(move || {
            while events.recv().is_ok() {
                if let Some(active) = shared().as_mut() {
                    // On failure discovery retries and reports the error to the stream.
                    let _ = active.apply();
                }
            }
        })?;
    Ok(pw::watch(Arc::new(move || {
        let _ = wake.try_send(());
    })))
}

impl Shared {
    fn routed(&self, node: &Node) -> bool {
        self.moved
            .get(&node.serial)
            .is_some_and(|entry| entry.holds(node))
    }

    /// Reconcile both directions by node serial. A child can outlive its launcher,
    /// so restoring a move must not depend on finding the original parent again.
    fn apply(&mut self) -> Result<()> {
        self.retry = true;
        let connection = &self.connection;
        anyhow::ensure!(!connection.broken(), "the connection to PipeWire ended");
        let nodes = connection.nodes();
        let target = nodes
            .iter()
            .find(|node| node.is_sink() && node.name == self.sink.as_ref() && node.serial != 0)
            .map(|node| pw::Target {
                kind: Some("Spa:Id".to_owned()),
                value: node.serial.to_string(),
            });
        let owners: Vec<_> = {
            let closing = CLOSING.lock().unwrap_or_else(PoisonError::into_inner);
            self.owners
                .iter()
                .copied()
                .filter(|o| !closing.contains(&o.pid))
                .collect()
        };
        let count = self.moved.len();
        self.moved
            .retain(|serial, _| nodes.iter().any(|node| node.serial == *serial));
        let mut assign = Vec::new();
        let mut restore = Vec::new();
        for node in nodes.iter().filter(|n| n.plays() && n.serial != 0) {
            let ours = !owners.is_empty()
                && node
                    .pid
                    .is_some_and(|pid| crate::process::belongs_to(pid, &owners));
            if let Some(entry) = self.moved.get(&node.serial) {
                // Leave a manual choice alone for the rest of this lease.
                if !entry.holds(node) {
                    if !ours {
                        self.moved.remove(&node.serial);
                    }
                    continue;
                }
                if !ours {
                    restore.push(node);
                    continue;
                }
            }
            if ours
                && let Some(sink) = &target
                && node.target.as_ref().is_none_or(|t| t.value != sink.value)
            {
                assign.push(node);
            }
        }
        let mut failure = None;
        let mut writes = 0;
        for node in restore {
            let previous = self.moved[&node.serial].before.as_ref();
            if let Err(error) = connection.move_stream(node, previous) {
                failure = Some(error);
            } else {
                self.moved.remove(&node.serial);
                writes += 1;
            }
        }
        if writes != 0 {
            connection.flush_metadata()?;
        }
        if !assign.is_empty() || self.moved.len() != count {
            self.assign(&assign, target.as_ref())?;
        }
        if let Some(error) = failure {
            return Err(error);
        }
        anyhow::ensure!(
            owners.is_empty() || target.is_some(),
            "the game's virtual audio device is gone"
        );
        self.retry = false;
        Ok(())
    }

    /// Save a persistent sink's restore data once per changed group, before
    /// the first move. The common private-sink path does no file I/O.
    fn assign(&mut self, nodes: &[&Node], target: Option<&pw::Target>) -> Result<()> {
        let mut next = self.moved.clone();
        if let Some(sink) = target {
            for node in nodes {
                next.entry(node.serial)
                    .and_modify(|m| m.assigned.clone_from(&sink.value))
                    .or_insert_with(|| Move {
                        before: node.target.clone(),
                        assigned: sink.value.clone(),
                    });
            }
        }
        if let Some(path) = &self.journal {
            if next.is_empty() {
                forget(path)?;
            } else {
                let cookie = self.connection.cookie();
                anyhow::ensure!(cookie != 0, "missing PipeWire server identity");
                butterpollo_session::state::atomic_write(
                    path,
                    &serde_json::to_vec(&(cookie, &next))?,
                )?;
            }
        }
        let mut failure = None;
        for node in nodes {
            if let Err(error) = self.connection.move_stream(node, target) {
                next.remove(&node.serial);
                failure = Some(error);
            }
        }
        self.moved = next;
        if !nodes.is_empty() {
            self.connection.flush_metadata()?;
        }
        failure.map_or(Ok(()), Err)
    }

    fn release(&mut self, owner: Identity) {
        if let Some(at) = self.owners.iter().position(|p| *p == owner) {
            self.owners.swap_remove(at);
            if !self.owners.contains(&owner)
                && let Err(error) = self.apply()
            {
                tracing::warn!(%error, "could not restore the game's audio route");
            }
        }
    }
}

/// The game's process played on a virtual sink while this lives.
pub struct AppRoute {
    exe: String,
    owner: Identity,
    sink: Arc<str>,
}
impl AppRoute {
    /// Play process `pid` on the configured `virtual_sink`, else on a sink of the host's.
    pub fn acquire(config: &Config, directory: &Path, pid: u32) -> Result<Self> {
        let connection = pw::connect()?;
        let owner = identity(pid);
        if owner.started == 0 || streams(&connection.nodes(), &[owner]).next().is_none() {
            return Err(NoSoundYet.into());
        }
        Self::acquire_tree(config, directory, connection, owner)
    }

    /// Install one lease for the entire verified game before it starts to
    /// play. New children are picked up by the graph watch immediately.
    pub fn follow(
        route: &mut Option<Self>,
        config: &Config,
        directory: &Path,
        process: Option<&crate::process::AudioProcess>,
    ) -> Result<()> {
        let Some(process) = process.filter(|p| p.alive()) else {
            *route = None;
            return Ok(());
        };
        if let Some(lease) = route.as_ref()
            && lease.owner == process.identity
            && let Some(active) = shared().as_mut()
            && Arc::ptr_eq(&lease.sink, &active.sink)
            && !active.connection.broken()
            && active.own.as_ref().is_none_or(VirtualSink::alive)
        {
            if active.retry {
                active.apply()?;
            }
            return Ok(());
        }
        let connection = pw::connect()?;
        *route = Some(Self::acquire_tree(
            config,
            directory,
            connection,
            process.identity,
        )?);
        Ok(())
    }

    fn acquire_tree(
        config: &Config,
        directory: &Path,
        connection: Arc<pw::Connection>,
        owner: Identity,
    ) -> Result<Self> {
        let mut slot = shared();
        if let Some(mut old) = slot.take_if(|s| {
            !Arc::ptr_eq(&s.connection, &connection)
                || s.own.as_ref().is_some_and(|sink| !sink.alive())
        }) {
            old.owners.clear();
            let _ = old.apply();
        }
        if slot.is_none() {
            let wanted = config.get("virtual_sink", "");
            let named = endpoints()?.into_iter().find(|e| {
                !wanted.is_empty() && (e.id == wanted || e.name.eq_ignore_ascii_case(wanted))
            });
            let (sink, own) = match named {
                Some(endpoint) => {
                    recover(directory)?;
                    (endpoint.id, None)
                }
                None => {
                    let own = connection.create_sink(SINK, "Rubylight Game Audio", 8)?;
                    (SINK.to_owned(), Some(own))
                }
            };
            *slot = Some(Shared {
                connection,
                sink: sink.into(),
                retry: false,
                journal: own.is_none().then(|| directory.join(JOURNAL)),
                own,
                owners: vec![],
                moved: BTreeMap::new(),
                _watch: watch()?,
            });
        }
        let active = slot.as_mut().expect("set above");
        active.owners.push(owner);
        let route = Self {
            exe: crate::process::image_path(owner.pid)
                .unwrap_or_default()
                .to_lowercase(),
            owner,
            sink: active.sink.clone(),
        };
        let applied = active.apply();
        drop(slot);
        applied?;
        Ok(route)
    }
    /// The routed program's path, in lower case.
    pub fn program(&self) -> &str {
        &self.exe
    }
    /// The device the user chose for the game: PipeWire keeps none apart from the default.
    pub fn users_device(&self) -> Option<&str> {
        None
    }
    /// Which of the game's processes left `unrouted`, or of these routes', play where the PC
    /// plays the game and not on the routes' sink.
    pub fn plays_elsewhere(routes: &[&AppRoute], unrouted: &[u32]) -> Result<OnThePc> {
        let nodes = pw::connect()?.nodes();
        let active = shared();
        let owners: Vec<_> = routes
            .iter()
            .map(|route| route.owner)
            .chain(unrouted.iter().copied().map(identity))
            .collect();
        let mut elsewhere: Vec<u32> = streams(&nodes, &owners)
            .filter(|stream| stream.running && !active.as_ref().is_some_and(|r| r.routed(stream)))
            .filter_map(|stream| stream.pid)
            .collect();
        elsewhere.sort_unstable();
        elsewhere.dedup();
        Ok(OnThePc {
            pids: elsewhere,
            maybe_voice: false,
        })
    }
}
impl Drop for AppRoute {
    fn drop(&mut self) {
        let mut slot = shared();
        let Some(shared) = slot.as_mut() else { return };
        if !Arc::ptr_eq(&self.sink, &shared.sink) {
            return;
        }
        shared.release(self.owner);
        if shared.owners.is_empty() {
            let old = slot.take();
            drop(slot);
            drop(old);
        }
    }
}

const JOURNAL: &str = "game-audio-route.json";

fn forget(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
        _ => Ok(()),
    }
}

/// A host-created sink goes away with its process. Restore a named sink's moves
/// only on the same server, for the same stream and an unchanged destination.
pub fn recover(directory: &Path) -> Result<()> {
    let path = directory.join(JOURNAL);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    let (cookie, saved): (u32, BTreeMap<u64, Move>) = serde_json::from_slice(&bytes)?;
    let connection = pw::connect()?;
    if cookie != 0 && connection.cookie() == cookie {
        for node in connection.nodes() {
            if node.plays()
                && let Some(entry) = saved.get(&node.serial)
                && entry.holds(&node)
            {
                connection.move_stream(&node, entry.before.as_ref())?;
            }
        }
        connection.flush_metadata()?;
    }
    forget(&path)
}
/// The host is about to stop processes `pids`: they are not routed until this drops.
pub fn put_back(_directory: &Path, pids: impl FnOnce() -> Result<Vec<u32>>) -> Result<Closing> {
    let pids = pids()?;
    CLOSING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .extend(&pids);
    Ok(Closing { pids })
}
/// Programs the host stops: routed again once this drops.
pub struct Closing {
    pids: Vec<u32>,
}
impl Drop for Closing {
    fn drop(&mut self) {
        CLOSING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|pid| !self.pids.contains(pid));
    }
}
