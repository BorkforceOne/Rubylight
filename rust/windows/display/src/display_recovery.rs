//! Durable display restoration after an abort, crash or service termination.
use crate::display::{Guard, Snapshot, Topology, timing_matches_exact};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

#[cfg(test)]
use std::{os::windows::io::AsRawHandle, process::Command};
#[cfg(test)]
use windows::Win32::{Foundation::*, System::Threading::*};

mod dpi;
mod dpi_settle;
mod hooks;
mod passes;
mod restore;
mod watcher;

pub use dpi::{DpiBaseline, join_pending_restore, settle_scale, while_leasing};
pub use hooks::{RecoveryHooks, initialize_with, set_hooks, wait_and_recover_with};
#[cfg(test)]
use restore::{
    ABSENT_EXPIRY_GRACE, expired_absent, restore_turned, restored, restored_all,
    retain_drifted_baseline,
};
use restore::{RecoverScope, recover, recover_with_scope};
pub(crate) use restore::{restore_mode_needed, restore_scale_needed};
pub use watcher::wait_and_recover;
#[cfg(test)]
use watcher::{KILLED_WATCH_EXIT_MS, stop_watch, wait_for_watch, watch_done};
use watcher::{finish_watch, identity, lock, watch};

type Mode = (u32, u32, u32);
#[derive(Clone, Default, Serialize, Deserialize)]
struct Entry {
    output: String,
    mode: Option<(Mode, Mode)>,
    #[serde(default)]
    mode_rate: Option<(Mode, Mode)>,
    /// Before readback, only combinations of the source and requested timing
    /// belong to this transition. Older journals start at the desktop timing.
    #[serde(default)]
    mode_rate_requested: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode_from: Option<Mode>,
    /// Reference orientation for physical timings, independent of rotation ownership.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode_rotation: Option<u32>,
    hdr: Option<(bool, bool)>,
    #[serde(default)]
    position: Option<(
        butterpollo_media_policy::topology::Position,
        butterpollo_media_policy::topology::Position,
    )>,
    #[serde(default)]
    profile: Option<(Option<String>, String, bool)>,
    #[serde(default)]
    external: bool,
    #[serde(default)]
    audio: bool,
    #[serde(default)]
    microphone: bool,
    #[serde(default)]
    arrangement: Option<(
        crate::display::Snapshot,
        Vec<butterpollo_media_policy::topology::Node>,
    )>,
    #[serde(default)]
    baseline: Option<(crate::display::Snapshot, Vec<String>)>,
    #[serde(default)]
    activation: Option<(
        crate::display::Snapshot,
        Vec<butterpollo_media_policy::topology::Node>,
    )>,
    /// A `DISPLAYCONFIG_ROTATION`, (original, applied).
    #[serde(default)]
    rotation: Option<(u32, u32)>,
    /// The Windows scale in percent, (original, applied).
    #[serde(default)]
    scale: Option<(u32, u32)>,
    /// The recorded `scale` applied value is the one requested before the
    /// apply: after a crash, recovery puts the original back whenever the
    /// display shows anything else, as it cannot tell what landed.
    #[serde(default)]
    scale_requested: bool,
    /// Every physical display's Windows scale (device id to percent) from
    /// before a virtual display joined the desktop ([`DpiBaseline`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dpi_baseline: Option<BTreeMap<String, u32>>,
    /// Inherited from a prior crashed host while this process already started streaming.
    #[serde(default, skip_serializing_if = "is_false")]
    stale: bool,
    /// Independent crash-staleness flag for `profile` so adopting or mutating
    /// `Guard` settings on the same display never orphans a crashed ICC profile,
    /// and a live `profile()` call on a display with stale `Guard` fields is never
    /// mistakenly reverted by `StaleOnly` recovery. `None` falls back to `stale`
    /// for journals serialized by older hosts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    profile_stale: Option<bool>,
    /// Independent crash-staleness flag for `position`, with the same semantics
    /// as `profile_stale`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    position_stale: Option<bool>,
    /// Recorded for a Rubylight virtual display: the driver removes it with
    /// its host, so an absent virtual entry expires on its second
    /// consecutive absence instead of being kept for a display that will
    /// never return as-is.
    #[serde(default, skip_serializing_if = "is_false")]
    virtual_display: bool,
    /// Unix-epoch millis when recovery first found this display absent from
    /// every available target. A physical entry absent this long
    /// ([`restore::ABSENT_EXPIRY_GRACE`]) is quarantined aside and dropped,
    /// so a display unplugged for good cannot pend recovery forever; a
    /// virtual entry expires at the next recovery that still finds it
    /// absent (see [`restore::expired_absent`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    absent_since_unix_ms: Option<u64>,
    /// Follow the current desktop for these settings once their individual
    /// leases are gone. A layout can outlive a successful restore or a manual edit.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    manual_turns: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    manual_timings: BTreeSet<String>,
    /// A partial layout committed, but its effect on this display is still unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unverified: Option<LayoutTarget>,
    /// How the passes over this entry's saved layout went, so that they end.
    #[serde(default, skip_serializing_if = "passes::Passes::none")]
    passes: passes::Passes,
}
fn is_false(value: &bool) -> bool {
    !*value
}
impl Entry {
    fn pending_settings(&self) -> Pending {
        Pending {
            hdr: self.hdr,
            mode: self.mode_rate,
            mode_requested: self.mode_rate_requested,
            mode_from: self.mode_from,
            mode_rotation: self.mode_rotation,
            profile: self
                .profile
                .as_ref()
                .map(|(original, applied, _)| (original.clone(), applied.clone())),
            rotation: self.rotation,
            scale: self.scale,
            scale_requested: self.scale_requested,
        }
    }
    fn clear_timing(&mut self) {
        self.mode_rate = None;
        self.mode_rate_requested = false;
        self.mode_from = None;
        self.mode_rotation = None;
    }

    fn mark_all_stale(&mut self) {
        self.stale = true;
        self.profile_stale = Some(self.profile.is_some());
        self.position_stale = Some(self.position.is_some());
    }
    fn is_profile_stale(&self) -> bool {
        self.profile.is_some() && self.profile_stale.unwrap_or(self.stale)
    }
    fn is_position_stale(&self) -> bool {
        self.position.is_some() && self.position_stale.unwrap_or(self.stale)
    }
    fn has_live_subsystem(&self) -> bool {
        (self.guard_pending() && !self.stale)
            || (self.profile.is_some() && !self.is_profile_stale())
            || (self.position.is_some() && !self.is_position_stale())
    }
    fn layout_pending(&self) -> bool {
        self.arrangement.is_some() || self.baseline.is_some() || self.activation.is_some()
    }
    fn guard_pending(&self) -> bool {
        self.unverified.is_some()
            || self.mode.is_some()
            || self.hdr.is_some()
            || self.mode_rate.is_some()
            || self.external
            || self.audio
            || self.microphone
            || self.layout_pending()
            || self.rotation.is_some()
            || self.scale.is_some()
            || self.dpi_baseline.as_ref().is_some_and(|b| !b.is_empty())
    }
    fn has_stale_pending(&self) -> bool {
        (self.stale && self.guard_pending()) || self.is_profile_stale() || self.is_position_stale()
    }
    fn pending(&self) -> bool {
        self.guard_pending() || self.profile.is_some() || self.position.is_some()
    }
}

/// Keep the final turn for every later layout, including a successful
/// individual restore that outlives a failed arrangement.
pub(crate) fn restore_turn(
    previous: u32,
    applied: u32,
    current: u32,
    set: impl FnOnce(u32) -> Result<()>,
) -> Result<(u32, u32)> {
    if current == applied {
        set(previous)?;
        Ok((previous, previous))
    } else {
        Ok((previous, current))
    }
}

/// Set `previous` back when a display still has the value a stream applied:
/// one the user has changed since stays theirs.
pub(crate) fn put_back<T: PartialEq>(
    current: Result<T>,
    previous: T,
    applied: T,
    set: impl FnOnce(T) -> Result<()>,
) -> Result<()> {
    if current? == applied {
        set(previous)
    } else {
        Ok(())
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Journal {
    pid: u32,
    started: u64,
    entries: BTreeMap<String, Entry>,
}

static PATH: OnceLock<PathBuf> = OnceLock::new();
static PENDING_STARTUP: AtomicBool = AtomicBool::new(false);

fn quarantine_corrupt(path: &Path) -> PathBuf {
    let quarantine = path.with_extension("corrupt.json");
    let _ = std::fs::remove_file(&quarantine);
    if std::fs::rename(path, &quarantine).is_err() {
        let _ = std::fs::remove_file(path);
    }
    quarantine
}

fn read_journal(path: &Path) -> Result<Journal> {
    let mut tries = 0;
    let bytes = loop {
        match std::fs::read(path).map_err(anyhow::Error::from) {
            Err(error) if held(&error) && tries < 5 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            read => break read?,
        }
    };
    Ok(serde_json::from_slice(&bytes)?)
}

/// Whether [`read_journal`] failed because another program, such as a virus scanner, has the
/// file open (`ERROR_SHARING_VIOLATION`, `ERROR_LOCK_VIOLATION`). Such a file is not set aside
/// like a damaged one: it is the only record of the layout to put back, and can be read later.
fn held(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| matches!(error.raw_os_error(), Some(32 | 33)))
}

fn has_pending_recovery_entries(journal: &Journal, current_pid: u32) -> bool {
    if journal.pid != current_pid {
        journal.entries.values().any(Entry::pending)
    } else {
        journal.entries.values().any(Entry::has_stale_pending)
    }
}

fn path_has_pending_recovery(path: &Path) -> bool {
    if !path.exists() {
        return false;
    }
    match read_journal(path) {
        Ok(journal) => has_pending_recovery_entries(&journal, std::process::id()),
        Err(_) => true,
    }
}

/// Take the journal and undo what an interrupted host left behind. An
/// incomplete recovery or an unreadable journal (quarantined to
/// `display-recovery.corrupt.json`) is returned for logging rather than stopping
/// host startup.
pub fn initialize(directory: &Path) -> Result<Option<anyhow::Error>> {
    let path = directory.join("display-recovery.json");
    let incomplete = initialize_in(&path, recover)?;
    PATH.set(path)
        .map_err(|_| anyhow::anyhow!("display recovery already initialized"))?;
    Ok(incomplete)
}

fn initialize_in(
    path: &Path,
    recover_fn: impl FnOnce(&Path) -> Result<()>,
) -> Result<Option<anyhow::Error>> {
    initialize_in_with(path, &PENDING_STARTUP, recover_fn)
}

fn initialize_in_with(
    path: &Path,
    pending_flag: &AtomicBool,
    recover_fn: impl FnOnce(&Path) -> Result<()>,
) -> Result<Option<anyhow::Error>> {
    let _guard = lock(path)?;
    let mut incomplete = None;
    if path.exists() {
        match read_journal(path) {
            Ok(journal) => {
                if identity(journal.pid)? == Some(journal.started)
                    && journal.pid != std::process::id()
                {
                    bail!("another host owns this display recovery journal");
                }
                incomplete = recover_fn(path).err();
            }
            // Left where it is, and pending below: the host tries again once it is idle.
            Err(error) if held(&error) => {
                incomplete = Some(error.context(format!("reading {}", path.display())));
            }
            Err(error) => {
                let quarantine = quarantine_corrupt(path);
                tracing::warn!(
                    path = %path.display(),
                    quarantined = %quarantine.display(),
                    error = %format!("{error:#}"),
                    "display recovery journal was unreadable; quarantined so the host can start"
                );
                incomplete = Some(anyhow::anyhow!(
                    "quarantined unreadable display recovery journal ({}): {error:#}",
                    quarantine.display()
                ));
            }
        }
    }
    pending_flag.store(path_has_pending_recovery(path), Ordering::Release);
    Ok(incomplete)
}

/// Whether startup recovery left unfinished display restoration from an earlier
/// interrupted session.
pub fn has_pending() -> bool {
    PENDING_STARTUP.load(Ordering::Acquire)
}

/// Retry unfinished startup display recovery, if any entries remain from a
/// previous host. Returns `Ok(true)` when leftover entries were restored,
/// `Ok(false)` when nothing remains or only live entries of this host exist.
pub fn recover_pending() -> Result<bool> {
    if !has_pending() {
        return Ok(false);
    }
    let Some(path) = PATH.get() else {
        PENDING_STARTUP.store(false, Ordering::Release);
        return Ok(false);
    };
    recover_pending_at_with(path, &PENDING_STARTUP, recover)
}

#[cfg(test)]
fn recover_pending_at(path: &Path, recover_fn: impl FnOnce(&Path) -> Result<()>) -> Result<bool> {
    let flag = AtomicBool::new(true);
    recover_pending_at_with(path, &flag, recover_fn)
}

fn recover_pending_at_with(
    path: &Path,
    pending_flag: &AtomicBool,
    recover_fn: impl FnOnce(&Path) -> Result<()>,
) -> Result<bool> {
    let _guard = lock(path)?;
    if !path.exists() {
        pending_flag.store(false, Ordering::Release);
        return Ok(false);
    }
    let journal = match read_journal(path) {
        Ok(journal) => journal,
        Err(error) if held(&error) => {
            return Err(error.context(format!("reading {}", path.display())));
        }
        Err(error) => {
            let quarantine = quarantine_corrupt(path);
            tracing::warn!(
                quarantined = %quarantine.display(),
                error = %format!("{error:#}"),
                "quarantined unreadable display recovery journal during pending retry"
            );
            pending_flag.store(false, Ordering::Release);
            return Ok(false);
        }
    };
    let current = std::process::id();
    if !has_pending_recovery_entries(&journal, current) {
        // Every entry belongs to a live stream or monitor lease in this host.
        pending_flag.store(false, Ordering::Release);
        return Ok(false);
    }
    if journal.pid != 0 && journal.pid != current && identity(journal.pid)? == Some(journal.started)
    {
        anyhow::bail!("another host owns this display recovery journal");
    }
    let result = recover_fn(path);
    let still_pending = path_has_pending_recovery(path);
    pending_flag.store(still_pending, Ordering::Release);
    result?;
    if still_pending {
        anyhow::bail!("display recovery still has disconnected displays pending restoration");
    }
    Ok(true)
}

fn change(id: &str, output: &str, update: impl FnOnce(&mut Entry)) -> Result<()> {
    change_journal(|journal| update(live_entry(journal, id, output)))
}

fn live_entry<'a>(journal: &'a mut Journal, id: &str, output: &str) -> &'a mut Entry {
    let entry = journal.entries.entry(id.into()).or_default();
    entry.output = output.into();
    entry.stale = false;
    // Recording a change for a display that is here now ends any
    // absent-everywhere window recovery had counted against it.
    entry.absent_since_unix_ms = None;
    entry.passes = Default::default();
    entry
}

/// Take over the entry an earlier stream left for `id`, before a new stream changes the
/// display: deferred `recover_pending()` passes leave it to that stream, and of what was
/// `found` only what is `left` stays. A setting somebody changed since is theirs, and as
/// an entry's original wins over a newer one, it would come back over that change.
pub fn adopt(id: &str, output: &str, found: &Pending, left: &Pending) -> Result<()> {
    adopt_observed(id, output, found, left, None, None)
}

/// As `adopt`, with the latest physical rotation and any timing read with it.
pub(crate) fn adopt_observed(
    id: &str,
    output: &str,
    found: &Pending,
    left: &Pending,
    rotation: Option<u32>,
    mode: Option<Mode>,
) -> Result<()> {
    if PATH.get().is_none() {
        return Ok(());
    }
    change_journal(|journal| adopt_in(journal, id, output, found, left, rotation, mode))
}

fn adopt_in(
    journal: &mut Journal,
    id: &str,
    output: &str,
    found: &Pending,
    left: &Pending,
    rotation: Option<u32>,
    mode: Option<Mode>,
) {
    forget_changed(live_entry(journal, id, output), found, left);
    let manual = ManualDisplay::observed(found, left, rotation, mode);
    if manual.changed() {
        manual.remember(journal, id, false);
    }
}

/// Desktop settings to keep after a manual edit or a completed restore.
/// Any remaining layout must agree with the individual display.
#[derive(Default)]
pub(crate) struct ManualDisplay {
    /// Original and final Windows rotations.
    pub turn: Option<(u32, u32)>,
    /// Final timing and the orientation its dimensions are expressed in.
    pub timing: Option<(Mode, Option<u32>)>,
}

impl ManualDisplay {
    fn observed(
        found: &Pending,
        left: &Pending,
        rotation: Option<u32>,
        mode: Option<Mode>,
    ) -> Self {
        Self {
            turn: found
                .rotation
                .filter(|_| left.rotation.is_none())
                .map(|r| r.0)
                .zip(rotation),
            timing: mode
                .filter(|_| found.mode.is_some() && left.mode.is_none())
                .map(|m| (m, rotation)),
        }
    }

    fn changed(&self) -> bool {
        self.turn.is_some() || self.timing.is_some()
    }

    pub(crate) fn save(&self, id: &str) -> Result<()> {
        if self.changed() {
            change_journal(|journal| {
                self.remember(journal, id, false);
            })?;
        }
        Ok(())
    }

    fn remember(&self, journal: &mut Journal, id: &str, stale_only: bool) -> bool {
        let mut changed = false;
        let mut turn = self.turn;
        let mut timing = self.timing;
        if let Some(entry) = journal.entries.get_mut(id) {
            if let Some((original, _)) = self.turn {
                if entry.mode_rate.is_some() {
                    changed |= entry.mode_rotation.is_none();
                    entry.mode_rotation.get_or_insert(original);
                }
                changed |= entry.rotation.take().is_some();
            }
            if self.timing.is_some() {
                changed |= entry.mode_rate.is_some();
                entry.clear_timing();
            }
            // The guard can be the first reader after a partial layout. Its
            // old applied value cannot distinguish a fallback from an edit.
            if let Some(mut target) = entry.unverified {
                let observed = target.differences(
                    self.turn.map(|(_, actual)| actual),
                    self.timing.map(|(mode, reference)| {
                        crate::display::before_turn(mode, target.reference.zip(reference))
                    }),
                );
                if self.turn.is_some() {
                    changed |= target.rotation.take().is_some();
                }
                if self.timing.is_some() {
                    changed |= target.timing.take().is_some();
                }
                entry.record_fallback(Fallback::Observed(observed));
                entry.unverified =
                    (target.rotation.is_some() || target.timing.is_some()).then_some(target);
            }
            // A layout retry must agree with the individual restore, even
            // when only the individual write succeeded on the last pass.
            if let Some((original, _)) = entry.rotation {
                turn = Some((original, original));
            }
            if let Some((original, _)) = entry.mode_rate {
                timing = Some((
                    original,
                    entry.mode_rotation.or(entry.rotation.map(|r| r.0)),
                ));
            }
        }
        if turn.is_none() && timing.is_none() {
            return changed;
        }
        for entry in journal
            .entries
            .values_mut()
            .filter(|e| !stale_only || e.stale)
        {
            for before in [
                entry.arrangement.as_mut().map(|(before, _)| before),
                entry.activation.as_mut().map(|(before, _)| before),
                entry.baseline.as_mut().map(|(before, _)| before),
            ]
            .into_iter()
            .flatten()
            {
                if !before.nodes.iter().any(|node| node.device_id == id) {
                    continue;
                }
                // A timing can be the last record of a relinquished turn,
                // including when this display woke after the first snapshot.
                if turn.is_some() || timing.is_some_and(|(_, reference)| reference.is_some()) {
                    changed |= entry.manual_turns.insert(id.to_owned());
                }
                if let Some((original, current)) = turn {
                    changed |= before.remember_rotation(id, original, current);
                }
                if let Some((mode, reference)) = timing {
                    changed |= entry.manual_timings.insert(id.to_owned());
                    changed |= before.remember_timing(id, mode, reference);
                }
            }
        }
        changed
    }
}

fn forget_changed(e: &mut Entry, found: &Pending, left: &Pending) {
    if found.hdr != left.hdr {
        e.hdr = None;
    }
    if found.mode != left.mode {
        e.clear_timing();
    } else if found.mode_rotation != left.mode_rotation {
        e.mode_rotation = left.mode_rotation;
    }
    if found.rotation != left.rotation {
        e.rotation = None;
    }
    if found.scale.is_some() && left.scale.is_none() {
        e.scale = None;
        e.scale_requested = false;
    }
}

/// Mark `id` as a Rubylight virtual display, so recovery expires its entry
/// at once when the device is absent instead of keeping a driver-owned
/// display that departed with its host. Call alongside the change that
/// makes the entry pending (the retain in `change_journal` keeps it then).
pub fn mark_virtual(id: &str) -> Result<()> {
    change_journal(|journal| {
        if let Some(entry) = journal.entries.get_mut(id) {
            entry.virtual_display = true;
        }
    })
}

fn update_journal_at(
    path: &Path,
    current_pid: u32,
    current_started: u64,
    update: impl FnOnce(&mut Journal),
) -> Result<(Journal, Journal)> {
    let mut journal: Journal = if path.exists() {
        match read_journal(path) {
            Ok(mut existing) => {
                // Keep un-recovered entries from a prior host marked stale so `recover_pending`
                // still restores them after this host writes its own PID.
                if existing.pid != current_pid && !existing.entries.is_empty() {
                    for leftover in existing.entries.values_mut() {
                        leftover.mark_all_stale();
                    }
                }
                existing
            }
            Err(error) if held(&error) => {
                return Err(error.context(format!("reading {}", path.display())));
            }
            Err(error) => {
                let quarantine = quarantine_corrupt(path);
                tracing::warn!(
                    quarantined = %quarantine.display(),
                    error = %format!("{error:#}"),
                    "quarantined unreadable display recovery journal before recording change"
                );
                Journal::default()
            }
        }
    } else {
        Journal::default()
    };
    let prior = journal.clone();
    journal.pid = current_pid;
    journal.started = current_started;
    update(&mut journal);
    journal.entries.retain(|_, entry| entry.pending());
    butterpollo_session::state::write_json(path, &journal)?;
    Ok((prior, journal))
}

/// [`change`] for an update that spans entries.
fn change_journal(update: impl FnOnce(&mut Journal)) -> Result<()> {
    let path = PATH.get().context("display recovery is not initialized")?;
    let guard = lock(path)?;
    let current_pid = std::process::id();
    let current_started = identity(current_pid)?.context("host identity unavailable")?;
    let (prior, journal) = update_journal_at(path, current_pid, current_started, update)?;
    PENDING_STARTUP.store(
        has_pending_recovery_entries(&journal, current_pid),
        Ordering::Release,
    );
    if journal.entries.is_empty() {
        drop(guard);
        return finish_watch(path);
    }
    if let Err(e) = watch(path) {
        butterpollo_session::state::write_json(path, &prior)?;
        PENDING_STARTUP.store(
            has_pending_recovery_entries(&prior, current_pid),
            Ordering::Release,
        );
        return Err(e);
    }
    Ok(())
}

// A pending entry's original value wins over a newer "before": an entry kept
// for a display that was away holds the value to restore, and a later stream
// would otherwise record the changed value as the original.
pub fn mode(id: &str, output: &str, before: Mode, applied: Mode) -> Result<()> {
    change(id, output, |e| {
        e.mode = Some((e.mode.map_or(before, |(original, _)| original), applied))
    })
}

/// Keep the manual baseline and the arrangement consistent across a crash.
/// A failed journal write stops the layout before Windows can replace it.
pub(crate) fn manual_mode(id: &str, mode: Mode, reference: Option<u32>) -> Result<()> {
    ManualDisplay {
        timing: Some((mode, reference)),
        ..Default::default()
    }
    .save(id)
}

fn saved_arrangement(journal: &mut Journal) -> Option<&mut crate::display::Snapshot> {
    journal
        .entries
        .get_mut("display-arrangement")?
        .arrangement
        .as_mut()
        .map(|(before, _)| before)
}

pub(crate) fn record_mode(
    id: &str,
    output: &str,
    before: Mode,
    applied: Mode,
    pending_from: Option<Mode>,
    reference: Option<u32>,
) -> Result<()> {
    change(id, output, |e| {
        note_mode(e, before, applied, pending_from, reference)
    })
}

fn note_mode(
    e: &mut Entry,
    before: Mode,
    applied: Mode,
    pending_from: Option<Mode>,
    reference: Option<u32>,
) {
    e.mode_rate = Some((
        e.mode_rate.map_or(before, |(original, _)| original),
        applied,
    ));
    e.mode_rate_requested = pending_from.is_some();
    e.mode_from = pending_from.filter(|from| *from != before);
    e.mode_rotation = reference;
}

/// Like [`record_mode`] for a virtual display. The
/// entry carries its mark ([`mark_virtual`]) from the first write on, so a host that dies in
/// between never leaves it waiting for a display that departed with the host.
pub fn virtual_mode(
    id: &str,
    output: &str,
    before: Mode,
    applied: Mode,
    requested: bool,
) -> Result<()> {
    change(id, output, |e| {
        note_virtual_mode(e, before, applied, requested)
    })
}

fn note_virtual_mode(e: &mut Entry, before: Mode, applied: Mode, requested: bool) {
    e.virtual_display = true;
    e.mode_rate = Some((
        e.mode_rate.map_or(before, |(original, _)| original),
        applied,
    ));
    e.mode_rate_requested = requested;
    e.mode_from = None;
    e.mode_rotation = None;
}

pub fn hdr(id: &str, output: &str, before: bool, applied: bool) -> Result<()> {
    change(id, output, |e| {
        e.hdr = Some((e.hdr.map_or(before, |(original, _)| original), applied))
    })
}

/// A display's rotation, as `DISPLAYCONFIG_ROTATION`.
pub fn rotation(id: &str, output: &str, before: u32, applied: u32) -> Result<()> {
    change(id, output, |e| {
        e.rotation = Some((e.rotation.map_or(before, |(original, _)| original), applied))
    })
}

/// A display's Windows scale, in percent, as it landed.
pub fn scale(id: &str, output: &str, before: u32, applied: u32) -> Result<()> {
    scale_entry(id, output, before, applied, false)
}

/// Journal the scale a stream is about to apply, before the apply; [`scale`]
/// records what landed afterwards.
pub fn scale_requested(id: &str, output: &str, before: u32, requested: u32) -> Result<()> {
    scale_entry(id, output, before, requested, true)
}

/// A stream that leases a display's scale restores it itself, so the display
/// leaves the physical baseline and is not set twice.
fn scale_entry(id: &str, output: &str, before: u32, applied: u32, requested: bool) -> Result<()> {
    change_journal(|journal| {
        dpi::forget(journal, id);
        let e = journal.entries.entry(id.into()).or_default();
        e.output = output.into();
        e.stale = false;
        // Recording a scale change for a display that is here now ends any
        // absent-everywhere window recovery had counted against it.
        e.absent_since_unix_ms = None;
        e.scale = Some((e.scale.map_or(before, |(original, _)| original), applied));
        e.scale_requested = requested;
    })
}

pub fn external(pending: bool) -> Result<()> {
    change("external-limiter", "", |e| e.external = pending)
}

/// The graphics driver's own frame limit, beside RTSS's ([`external`]). The entry keeps the crash
/// watcher there. What it puts back is not a step of the display recovery, which must not wait for
/// a driver: the watcher does it afterwards (`win_bridge::recover_after_crash` in the host).
pub fn driver_limit(pending: bool) -> Result<()> {
    change("driver-frame-limit", "", |e| e.external = pending)
}

pub fn audio(pending: bool) -> Result<()> {
    change("audio-routing", "", |e| e.audio = pending)
}

pub fn microphone(pending: bool) -> Result<()> {
    change("microphone-routing", "", |e| e.microphone = pending)
}

pub fn arrangement(
    value: Option<(
        crate::display::Snapshot,
        Vec<butterpollo_media_policy::topology::Node>,
    )>,
) -> Result<()> {
    change("display-arrangement", "", |e| e.arrangement = value)
}

/// A watch can finish after the final guard. Retire only work observed
/// complete on that display. A sleeping display keeps its individual entry.
pub(crate) fn finish_watched_arrangement() -> Result<Option<Snapshot>> {
    let mut latest = None;
    change_journal(|journal| {
        let shown = Snapshot::capture_for_recovery().ok();
        latest = journal.finish_arrangement(shown.as_ref());
    })?;
    Ok(latest)
}

/// Check ownership immediately before each write. A guard may have
/// finished or a person edited the desktop while a retry waited.
pub(crate) fn restore_arrangement_with(
    write: impl FnOnce(&Snapshot, &Snapshot) -> Result<()>,
) -> Result<()> {
    let path = PATH.get().context("display recovery is not initialized")?;
    let (before, shown) = {
        // A guard writes its completed settings under this same lock. Never
        // pair an older desktop with the journal it wrote after that capture.
        let _guard = lock(path)?;
        let shown = Snapshot::capture_for_recovery()?;
        let Some(before) = prepare_arrangement_at(path, &shown, Guard::holds_timing)? else {
            return Ok(());
        };
        (before, shown)
    };
    let writes = Topology::layout_writes();
    let result = write(&before, &shown);
    if let Some(after) =
        restore::after_partial_layout(writes, &result, Snapshot::capture_for_recovery)
    {
        change_journal(|journal| {
            let Some(layout) = journal.entries.get_mut("display-arrangement") else {
                return;
            };
            if let Some((_, applied)) = &mut layout.arrangement {
                applied.clear();
            }
            let changes = layout.fallbacks(&before, &shown, after.as_ref().ok());
            journal.record_fallbacks(changes, false);
            journal.sync_guards();
        })?;
    }
    result
}

fn prepare_arrangement_at(
    path: &Path,
    shown: &Snapshot,
    held: impl Fn(&str) -> bool,
) -> Result<Option<Snapshot>> {
    let mut journal = read_journal(path)?;
    if saved_arrangement(&mut journal).is_none() {
        return Ok(None);
    }
    if restore::protect_layout(&mut journal, false, shown, held)? {
        butterpollo_session::state::write_json(path, &journal)?;
    }
    journal.sync_guards();
    Ok(journal
        .entries
        .remove("display-arrangement")
        .and_then(|entry| entry.arrangement)
        .map(|(before, _)| before))
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct LayoutTarget {
    rotation: Option<u32>,
    timing: Option<Mode>,
    reference: Option<u32>,
}

enum Fallback {
    Unverified(LayoutTarget),
    Observed(Pending),
}

impl LayoutTarget {
    fn observe(self, id: &str, after: Option<&Snapshot>) -> Fallback {
        let Some(after) = after.filter(|s| matches!(s.rotation.get(id), Some(1..=4))) else {
            return Fallback::Unverified(self);
        };
        let Some(actual) = after.timing_in(id, self.reference) else {
            return Fallback::Unverified(self);
        };
        Fallback::Observed(self.differences(after.rotation.get(id).copied(), Some(actual)))
    }

    fn differences(self, rotation: Option<u32>, timing: Option<Mode>) -> Pending {
        Pending {
            rotation: self
                .rotation
                .zip(rotation)
                .filter(|(wanted, actual)| wanted != actual),
            mode: self
                .timing
                .zip(timing)
                .filter(|(wanted, actual)| !timing_matches_exact(*wanted, *actual)),
            mode_rotation: self.reference,
            ..Default::default()
        }
    }
}

impl Entry {
    /// The preflight decided which settings this layout owns. After a
    /// confirmed partial write, what still differs from its target remains
    /// owed, even if Windows recalled the stream mode a guard just removed.
    fn fallbacks(
        &self,
        target: &Snapshot,
        shown: &Snapshot,
        after: Option<&Snapshot>,
    ) -> Vec<(String, Fallback)> {
        let mut changes = Vec::new();
        for id in self.manual_turns.union(&self.manual_timings) {
            if !shown.rotation.contains_key(id)
                || !target.nodes.iter().any(|n| n.active && &n.device_id == id)
            {
                continue;
            }
            let reference = target.rotation.get(id).copied();
            let wanted = LayoutTarget {
                rotation: reference.filter(|_| self.manual_turns.contains(id)),
                timing: target
                    .timing_in(id, reference)
                    .filter(|_| self.manual_timings.contains(id)),
                reference,
            };
            if wanted.rotation.is_none() && wanted.timing.is_none() {
                continue;
            }
            let change = wanted.observe(id, after);
            if !matches!(&change, Fallback::Observed(p) if p.mode.is_none() && p.rotation.is_none())
            {
                changes.push((id.clone(), change));
            }
        }
        changes
    }
}

impl Journal {
    fn finish_arrangement(&mut self, shown: Option<&Snapshot>) -> Option<Snapshot> {
        if let Some(shown) = shown {
            self.verify_fallbacks(shown, false);
            let layout = self.entries.get("display-arrangement")?;
            let ids: Vec<_> = layout
                .manual_turns
                .union(&layout.manual_timings)
                .cloned()
                .collect();
            for id in ids {
                if let Some(&turn @ 1..=4) = shown.rotation.get(&id) {
                    restore::protect_display(self, false, shown, &id, turn, false);
                }
            }
        }
        let (before, _) = self
            .entries
            .get_mut("display-arrangement")?
            .arrangement
            .take()?;
        Some(before)
    }

    fn sync_guards(&self) {
        let Some(layout) = self.entries.get("display-arrangement") else {
            return;
        };
        for id in layout.manual_turns.union(&layout.manual_timings) {
            let pending = self
                .entries
                .get(id)
                .map(Entry::pending_settings)
                .unwrap_or_default();
            Guard::follow_layout(id, pending);
        }
    }

    fn record_fallbacks(&mut self, changes: Vec<(String, Fallback)>, stale_only: bool) {
        for (id, change) in changes {
            let entry = self.entries.entry(id).or_insert_with(|| Entry {
                stale: stale_only,
                ..Default::default()
            });
            if entry.virtual_display || (stale_only && !entry.stale) {
                continue;
            }
            entry.record_fallback(change);
        }
    }

    // The first readable desktop is our only evidence of what Windows applied.
    // An edit before that read is indistinguishable from a driver fallback.
    fn verify_fallbacks(&mut self, live: &Snapshot, stale_only: bool) -> bool {
        let mut changed = false;
        for (id, entry) in &mut self.entries {
            if (!stale_only || entry.stale)
                && !entry.virtual_display
                && let Some(target) = entry.unverified
            {
                entry.record_fallback(target.observe(id, Some(live)));
                changed |= entry.unverified.is_none();
            }
        }
        changed
    }
}

impl Entry {
    fn record_fallback(&mut self, change: Fallback) {
        match change {
            Fallback::Unverified(target) => self.unverified = Some(target),
            Fallback::Observed(change) => {
                self.unverified = None;
                if let Some(mode) = change.mode {
                    self.clear_timing();
                    self.mode_rate = Some(mode);
                    self.mode_rotation = change.mode_rotation;
                }
                self.rotation = change.rotation.or(self.rotation);
            }
        }
    }
}

/// Adopt an unfinished arrangement before another stream journals its layout.
/// Otherwise a failed restore becomes the next stream's apparent baseline.
pub fn pending_arrangement() -> Result<Option<crate::display::Snapshot>> {
    let Some(path) = PATH.get() else {
        return Ok(None);
    };
    let _guard = lock(path)?;
    read_pending_arrangement(path)
}

pub(crate) fn read_pending_arrangement(path: &Path) -> Result<Option<crate::display::Snapshot>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut journal: Journal = serde_json::from_slice(&bytes)?;
    Ok(journal
        .entries
        .remove("display-arrangement")
        .and_then(|entry| entry.arrangement.map(|(before, _)| before)))
}

pub fn baseline(value: Option<(crate::display::Snapshot, Vec<String>)>) -> Result<()> {
    change("saved-display-baseline", "", |entry| entry.baseline = value)
}

pub fn activation(
    value: Option<(
        crate::display::Snapshot,
        Vec<butterpollo_media_policy::topology::Node>,
    )>,
) -> Result<()> {
    change("display-activation", "", |entry| entry.activation = value)
}

/// Adopt an unfinished display activation before another stream activates a
/// display or overwrites its baseline.
pub fn pending_activation() -> Result<
    Option<(
        crate::display::Snapshot,
        Vec<butterpollo_media_policy::topology::Node>,
    )>,
> {
    let Some(path) = PATH.get() else {
        return Ok(None);
    };
    let _guard = lock(path)?;
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut journal: Journal = serde_json::from_slice(&bytes)?;
    Ok(journal
        .entries
        .remove("display-activation")
        .and_then(|entry| entry.activation))
}

/// Put back what is still pending and forget it: whatever a display refuses or whichever is
/// away, nothing of the displays stays pending.
pub fn reset() -> Result<()> {
    dpi::join_pending_restore();
    let path = PATH.get().context("display recovery is not initialized")?;
    let guard = lock(path)?;
    let result = recover_with_scope(path, RecoverScope::All);
    PENDING_STARTUP.store(path_has_pending_recovery(path), Ordering::Release);
    drop(guard);
    if path.exists() {
        finish_watch(path)?;
    }
    result
}

/// What a kept entry holds for a display, which was away when a stream
/// ended: of each setting the original value and the one that stream
/// applied, which tells whether somebody changed it since.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pending {
    pub hdr: Option<(bool, bool)>,
    /// Width, height and refresh in millihertz.
    pub mode: Option<(Mode, Mode)>,
    /// Whether `mode`'s applied value was recorded before `set_mode_rate` finished.
    pub mode_requested: bool,
    /// A takeover or repair can start at a different timing from the original desktop.
    pub mode_from: Option<Mode>,
    pub mode_rotation: Option<u32>,
    pub profile: Option<(Option<String>, String)>,
    /// `DISPLAYCONFIG_ROTATION`s.
    pub rotation: Option<(u32, u32)>,
    /// Windows scales, in percent.
    pub scale: Option<(u32, u32)>,
    /// Whether `scale`'s applied value was recorded before the scale was set.
    pub scale_requested: bool,
}

/// What an earlier stream left to restore on a display. A stream that takes
/// the display over restores these rather than the values it finds, or its
/// release would clear the entry and leave them changed for good. A journal
/// that cannot be read counts as nothing pending; releasing it fails alike.
pub fn pending(id: &str) -> Pending {
    let Some(path) = PATH.get().filter(|p| p.exists()) else {
        return Pending::default();
    };
    lock(path)
        .and_then(|_guard| pending_in(path, id))
        .unwrap_or_else(|error| {
            tracing::warn!(error = %format!("{error:#}"), "display recovery journal is unreadable");
            Pending::default()
        })
}

pub(crate) fn pending_in(path: &Path, id: &str) -> Result<Pending> {
    let journal: Journal = serde_json::from_slice(&std::fs::read(path)?)?;
    Ok(journal
        .entries
        .get(id)
        .map(Entry::pending_settings)
        .unwrap_or_default())
}

pub fn release(id: &str) -> Result<()> {
    release_with(id, &ManualDisplay::default())
}

pub(crate) fn release_with(id: &str, completed: &ManualDisplay) -> Result<()> {
    let Some(path) = PATH.get().filter(|p| p.exists()) else {
        return Ok(());
    };
    let guard = lock(path)?;
    let journal = release_in_journal(path, id, completed)?;
    PENDING_STARTUP.store(
        has_pending_recovery_entries(&journal, std::process::id()),
        Ordering::Release,
    );
    let empty = journal.entries.is_empty();
    drop(guard);
    if empty {
        finish_watch(path)?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn release_in(path: &Path, id: &str) -> Result<()> {
    release_in_journal(path, id, &ManualDisplay::default()).map(|_| ())
}

fn release_in_journal(path: &Path, id: &str, completed: &ManualDisplay) -> Result<Journal> {
    let mut journal: Journal = serde_json::from_slice(&std::fs::read(path)?)?;
    if let Some(entry) = journal.entries.get_mut(id) {
        entry.mode = None;
        entry.clear_timing();
        entry.hdr = None;
        entry.rotation = None;
        entry.scale = None;
        entry.scale_requested = false;
        entry.stale = false;
    }
    // Release the old lease before recording any newly verified fallback.
    if completed.changed() {
        completed.remember(&mut journal, id, false);
    }
    journal.entries.retain(|_, e| e.pending());
    butterpollo_session::state::write_json(path, &journal)?;
    Ok(journal)
}

pub fn position(
    id: &str,
    output: &str,
    before: butterpollo_media_policy::topology::Position,
    applied: butterpollo_media_policy::topology::Position,
) -> Result<()> {
    change_journal(|journal| {
        let entry = journal.entries.entry(id.into()).or_default();
        entry.output = output.into();
        entry.position_stale = Some(false);
        entry.absent_since_unix_ms = None;
        let original = entry.position.map_or(before, |(orig, _)| orig);
        entry.position = Some((original, applied));
    })
}

pub fn release_position(id: &str) -> Result<()> {
    let Some(path) = PATH.get().filter(|p| p.exists()) else {
        return Ok(());
    };
    let guard = lock(path)?;
    let mut journal: Journal = serde_json::from_slice(&std::fs::read(path)?)?;
    if let Some(entry) = journal.entries.get_mut(id) {
        entry.position = None;
        entry.position_stale = None;
    }
    journal.entries.retain(|_, e| e.pending());
    butterpollo_session::state::write_json(path, &journal)?;
    PENDING_STARTUP.store(
        has_pending_recovery_entries(&journal, std::process::id()),
        Ordering::Release,
    );
    let empty = journal.entries.is_empty();
    drop(guard);
    if empty {
        finish_watch(path)?;
    }
    Ok(())
}

/// `before` is the profile to put back: [`crate::hdr_profile`] tells one an earlier
/// stream left on the display from one somebody chose since.
pub fn profile(
    id: &str,
    output: &str,
    before: Option<String>,
    applied: &str,
    system: bool,
) -> Result<()> {
    change_journal(|journal| {
        let entry = journal.entries.entry(id.into()).or_default();
        entry.output = output.into();
        entry.profile_stale = Some(false);
        entry.absent_since_unix_ms = None;
        entry.profile = Some((before, applied.into(), system));
    })
}

/// Record an unowned/deferred ICC profile recovery entry (`profile_stale = Some(true)`)
/// so startup `recover_pending()` restores it even after a failed `Lease::acquire`
/// wrote this host's PID into the journal.
pub fn defer_profile(
    id: &str,
    output: &str,
    before: Option<String>,
    applied: &str,
    system: bool,
) -> Result<()> {
    change_journal(|journal| {
        let entry = journal.entries.entry(id.into()).or_default();
        entry.output = output.into();
        entry.profile_stale = Some(true);
        entry.absent_since_unix_ms = None;
        entry.profile = Some((before, applied.into(), system));
    })
}

pub fn release_profile(id: &str) -> Result<()> {
    let Some(path) = PATH.get().filter(|p| p.exists()) else {
        return Ok(());
    };
    let guard = lock(path)?;
    let mut journal: Journal = serde_json::from_slice(&std::fs::read(path)?)?;
    if let Some(entry) = journal.entries.get_mut(id) {
        entry.profile = None;
        entry.profile_stale = None;
    }
    journal.entries.retain(|_, e| e.pending());
    butterpollo_session::state::write_json(path, &journal)?;
    PENDING_STARTUP.store(
        has_pending_recovery_entries(&journal, std::process::id()),
        Ordering::Release,
    );
    let empty = journal.entries.is_empty();
    drop(guard);
    if empty {
        finish_watch(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::{adopt_mode_in, replay_turned_mode};
