//! Saved display layouts and stream settings leases with restoration.

use super::hdr::{HdrAction, hdr_action, hdr_switch, restore_hdr};
use super::modes::{Observation, Timing};
use super::*;
use crate::display_recovery::Pending;

mod guard;
mod retained;
mod snapshot;

pub use guard::{DisplayDiagnostics, DisplayStatus, Guard};
pub use retained::Retained;
pub use snapshot::Snapshot;
#[cfg(test)]
use snapshot::scale_moved;
pub(crate) use snapshot::{over_if_refused, restore_was_refused};

type PositionChanges = std::collections::BTreeMap<
    String,
    (
        butterpollo_media_policy::topology::Position,
        butterpollo_media_policy::topology::Position,
    ),
>;
static POSITIONS: std::sync::Mutex<PositionChanges> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());
pub fn baseline_nodes() -> Result<Vec<butterpollo_media_policy::topology::Node>> {
    let mut nodes = Topology::query()?.nodes()?;
    let changes = crate::lock_unpoisoned(&POSITIONS);
    for node in &mut nodes {
        if let Some((before, _)) = changes.get(&node.device_id) {
            node.desired_position = *before;
        }
    }
    Ok(nodes)
}
pub fn apply_layout(nodes: &[butterpollo_media_policy::topology::Node]) -> Result<()> {
    use butterpollo_media_policy::topology::Kind;
    let mut topology = Topology::query()?;
    let monitors = topology.basic_monitors();
    let current = topology.nodes_of_monitors(&monitors)?;
    let mut moved = Vec::new();
    let mut prior_entries = Vec::new();
    let mut changes = crate::lock_unpoisoned(&POSITIONS);
    for node in nodes.iter().filter(|n| n.kind == Kind::Physical) {
        if let Some(old) = current.iter().find(|old| old.device_id == node.device_id) {
            let prior = changes.get(&node.device_id).copied();
            let before = prior.map_or(old.desired_position, |(before, _)| before);
            if before != node.desired_position {
                let output = monitors
                    .iter()
                    .find(|m| m.device_id == node.device_id)
                    .context("display disappeared")?
                    .display_name
                    .clone();
                crate::display_recovery::position(
                    &node.device_id,
                    &output,
                    before,
                    node.desired_position,
                )?;
                changes.insert(node.device_id.clone(), (before, node.desired_position));
                prior_entries.push((node.device_id.clone(), output.clone(), prior));
                moved.push((
                    node.device_id.clone(),
                    output,
                    before,
                    node.desired_position,
                ));
            }
        }
    }
    if let Err(error) = topology.set_positions(
        &nodes
            .iter()
            .map(|n| (n.device_id.clone(), n.desired_position))
            .collect(),
    ) {
        for (id, output, prior) in prior_entries {
            match prior {
                Some((orig, prev_applied)) => {
                    changes.insert(id.clone(), (orig, prev_applied));
                    let _ = crate::display_recovery::position(&id, &output, orig, prev_applied);
                }
                None => {
                    changes.remove(&id);
                    let _ = crate::display_recovery::release_position(&id);
                }
            }
        }
        return Err(error);
    }
    // Re-read Windows' actual landed positions so snapped coordinates still match on restore.
    if !moved.is_empty()
        && let Ok(after) = Topology::query().and_then(|t| t.nodes())
    {
        for (id, output, before, requested) in moved {
            if let Some(actual) = after.iter().find(|n| n.device_id == id)
                && actual.desired_position != requested
            {
                // Like the first write above: a journal that could not record
                // the snapped position is an error the caller sees (and can
                // retry), not a correction silently kept only in memory.
                crate::display_recovery::position(&id, &output, before, actual.desired_position)?;
                changes.insert(id, (before, actual.desired_position));
            }
        }
    }
    Ok(())
}
pub fn restore_positions() -> Result<()> {
    let mut changes = crate::lock_unpoisoned(&POSITIONS);
    if changes.is_empty() {
        return Ok(());
    }
    let mut topology = Topology::query()?;
    let nodes = topology.nodes()?;
    let positions: std::collections::BTreeMap<_, _> = changes
        .iter()
        .filter_map(|(id, (before, applied))| {
            nodes
                .iter()
                .find(|n| &n.device_id == id && n.desired_position == *applied)
                .map(|_| (id.clone(), *before))
        })
        .collect();
    if !positions.is_empty() {
        topology.set_positions(&positions)?;
    }
    let present_ids: Vec<String> = changes
        .keys()
        .filter(|id| nodes.iter().any(|n| &n.device_id == *id))
        .cloned()
        .collect();
    for id in &present_ids {
        crate::display_recovery::release_position(id)?;
        changes.remove(id);
    }
    Ok(())
}
// Every stream holds a settings lease, including streams that inherit an existing
// HDR mode. Restoration belongs to the last owner, so one client's departure
// cannot change the display underneath another client.
#[derive(Clone, Default)]
struct Settings {
    users: usize,
    /// (previous, applied).
    mode: Option<(Timing, Timing)>,
    /// Whether `mode`'s applied value was recorded before `set_mode_rate` finished.
    mode_requested: bool,
    /// The exact timing a pending write started from, before rotation.
    mode_from: Option<Timing>,
    /// The first stream's mode, superseded by a user's later selection.
    held: Option<Timing>,
    /// Orientation in which mode dimensions were acquired, even without a rotation lease.
    mode_rotation: Option<u32>,
    color: Option<(Monitor, bool, bool)>,
    /// A physical display's `DISPLAYCONFIG_ROTATION`, (previous, applied).
    rotation: Option<(u32, u32)>,
    /// A physical display's Windows scale in percent, (previous, applied).
    scale: Option<(u32, u32)>,
}
static SETTINGS: std::sync::Mutex<std::collections::BTreeMap<String, Settings>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());
/// The displays streams, paused game displays, launches being prepared and
/// remote monitors hold now, by device id.
pub fn leased_displays() -> Vec<String> {
    crate::lock_unpoisoned(&SETTINGS).keys().cloned().collect()
}
/// Whether a stream may change a display's mode or HDR. Only its sole user
/// may: a second stream keeps what the first one streams, whether or not
/// the first changed anything, and the encoder scales.
#[derive(Debug, PartialEq)]
enum Plan {
    Keep,
    Change,
}
/// `recorded`: the value an earlier stream applied to this display.
fn plan<T: PartialEq>(users: usize, recorded: Option<&T>, current: &T, requested: &T) -> Plan {
    if users > 1 || recorded.is_some() || current == requested {
        Plan::Keep
    } else {
        Plan::Change
    }
}
/// What of an earlier stream's `found` leftovers its successor on the display still puts back
/// at its end: a TV in standby then kept that stream's change, and without this the release
/// would clear the entry. Only what recovery would put back as well: a setting somebody
/// changed since is theirs, and the stream starts from it. One that cannot be read now is
/// kept, as the end of the stream compares it again.
fn still_left(
    found: &Pending,
    hdr: bool,
    mode: impl FnOnce() -> Result<Timing>,
    rotation: impl FnOnce() -> Result<u32>,
    scale: impl FnOnce() -> Result<u32>,
) -> Pending {
    use crate::display_recovery::restore_scale_needed;
    let current = (found.rotation.is_some() || found.mode_rotation.is_some())
        .then(rotation)
        .and_then(Result::ok);
    let mut left = Pending {
        hdr: found
            .hdr
            .filter(|(original, applied)| original != applied && hdr == *applied),
        scale: found.scale.and_then(|(original, applied)| match scale() {
            Ok(now) => restore_scale_needed(found.scale_requested, now, applied, original)
                .then_some((original, now)),
            Err(_) => Some((original, applied)),
        }),
        ..found.clone()
    };
    retain_timing(&mut left, current, mode);
    left
}

/// Recheck ownership whenever a probe succeeds, including the one used to
/// plan a new stream. A failed earlier probe can leave a manual edit unresolved.
fn retain_timing(left: &mut Pending, rotation: Option<u32>, mode: impl FnOnce() -> Result<Timing>) {
    // Older entries used the rotation lease as their only mode reference.
    // Keep that reference even when a manual turn ends the rotation lease.
    let reference = left.mode_rotation.or(left.rotation.map(|r| r.0));
    left.rotation = left.rotation.filter(|(original, applied)| {
        original != applied && rotation.is_none_or(|now| now == *applied)
    });
    let Some((original, applied)) = left.mode else {
        return;
    };
    if left.rotation.is_none() {
        left.mode_rotation = reference;
    }
    if original != applied || left.mode_requested {
        let Ok(now) = mode() else { return };
        if reference.is_some() && rotation.is_none() {
            return;
        }
        let turn = reference.zip(rotation);
        if crate::display_recovery::restore_mode_needed(
            left.mode_requested,
            before_turn(now, turn),
            applied,
            left.mode_from.unwrap_or(original),
        ) {
            return;
        }
    }
    left.mode = None;
    left.mode_requested = false;
    left.mode_from = None;
    left.mode_rotation = None;
}
/// `mode` in the shape the display had before `turn` (original, applied), in which a lease
/// records its modes: teardown turns the display back first.
fn before_turn(mode: Timing, turn: Option<(u32, u32)>) -> Timing {
    match turn {
        Some((original, applied)) if original.abs_diff(applied) % 2 == 1 => {
            (mode.1, mode.0, mode.2)
        }
        _ => mode,
    }
}
/// The mode to set again on a physical display that shows `now` although its first stream
/// `held` another. `turn`: its rotation (original, current).
fn recalled(held: Option<Timing>, turn: Option<(u32, u32)>, now: Timing) -> Option<Timing> {
    held.map(|held| before_turn(held, turn))
        .filter(|&held| !timing_matches(held, now))
}
/// A layout alone can land on a different rational rate accepted by the stream.
/// Record that observation at the layout boundary, never from a teardown probe.
fn observe_layout_mode(
    settings: &mut Settings,
    held: Timing,
    now: Timing,
    turn: Option<(u32, u32)>,
    journal: impl FnOnce(Timing, Timing) -> Result<()>,
) -> Result<()> {
    let (original, applied) = settings.mode.unwrap_or((held, held));
    let actual = before_turn(now, turn);
    if !settings.mode_requested && timing_matches_exact(applied, actual) {
        return Ok(());
    }
    settings.mode = Some((original, actual));
    settings.mode_requested = false;
    settings.mode_from = None;
    journal(original, actual)
}

/// The arrangement is captured *after* acquisition. Only replace a captured
/// timing owned by the physical lease. At release, preserve a later user mode
/// instead of replaying the baseline over it, even on an exclusive layout.
fn arrangement_mode(
    settings: &Settings,
    saved: Timing,
    live: Option<Observation>,
    saved_rotation: Option<u32>,
) -> Timing {
    let Some(held) = settings.held else {
        return saved;
    };
    let original = settings.mode.map_or(held, |(original, _)| original);
    let turn = settings
        .mode_rotation
        .zip(saved_rotation)
        .or(settings.rotation);
    let observed = match live {
        Some((live_turn, now)) => before_turn(now, live_turn),
        None => before_turn(saved, turn),
    };
    if owns_timing(settings, observed) {
        if live.is_some() {
            saved
        } else {
            before_turn(original, turn)
        }
    } else {
        before_turn(observed, turn)
    }
}

impl Snapshot {
    /// Compare a pending lease with what was visible before restoring any layout.
    pub(crate) fn observe_pending(&self, id: &str, left: &mut Pending) -> Option<Timing> {
        let (_, now) = self.observed_mode(id, None).ok()?;
        retain_timing(left, self.rotation.get(id).copied(), || Ok(now));
        Some(now)
    }

    fn observed_mode(&self, id: &str, reference: Option<u32>) -> Result<Observation> {
        let node = self
            .nodes
            .iter()
            .find(|n| n.active && n.device_id == id)
            .context("display missing from pre-arrival layout")?;
        let turn = match reference {
            Some(original) => Some((
                original,
                *self
                    .rotation
                    .get(id)
                    .context("pre-arrival rotation unavailable")?,
            )),
            None => None,
        };
        Ok((
            turn,
            (
                node.mode.width,
                node.mode.height,
                (node.mode.refresh_hz * 1000.).round() as u32,
            ),
        ))
    }

    pub(crate) fn remember_rotation(&mut self, id: &str, original: u32, rotation: u32) -> bool {
        if self.rotation.get(id) != Some(&rotation)
            && let Some(node) = self.nodes.iter_mut().find(|n| n.device_id == id)
        {
            let saved = self
                .rotation
                .insert(id.into(), rotation)
                .unwrap_or(original);
            if saved.abs_diff(rotation) % 2 == 1 {
                std::mem::swap(&mut node.mode.width, &mut node.mode.height);
            }
            return true;
        }
        false
    }

    pub(crate) fn remember_timing(
        &mut self,
        id: &str,
        timing: Timing,
        reference: Option<u32>,
    ) -> bool {
        let Some(node) = self.nodes.iter_mut().find(|n| n.device_id == id) else {
            return false;
        };
        let (width, height, rate) =
            before_turn(timing, reference.zip(self.rotation.get(id).copied()));
        let mode = &mut node.mode;
        let refresh = f64::from(rate) / 1000.;
        let changed = (mode.width, mode.height, mode.refresh_hz) != (width, height, refresh);
        (mode.width, mode.height, mode.refresh_hz) = (width, height, refresh);
        changed
    }

    /// Capture uses the snapshot itself. End-of-lease checks use the live
    /// display before Windows has a chance to retime it while restoring.
    pub(crate) fn physical_lease_modes(&mut self, ending: bool) -> bool {
        let mut changed = false;
        for node in self.nodes.iter_mut().filter(|n| n.active) {
            let id = &node.device_id;
            let Some(settings) = crate::lock_unpoisoned(&SETTINGS)
                .get(id)
                .filter(|s| s.held.is_some())
                .cloned()
            else {
                continue;
            };
            let live = if ending {
                match super::modes::observed_timing(id, settings.mode_rotation) {
                    Ok(observed) => Some(observed),
                    Err(error) => {
                        tracing::warn!(id, %error, "could not compare live display timing at teardown");
                        continue;
                    }
                }
            } else {
                None
            };
            let mode = &mut node.mode;
            let saved = (
                mode.width,
                mode.height,
                (mode.refresh_hz * 1000.).round() as u32,
            );
            let wanted = arrangement_mode(&settings, saved, live, self.rotation.get(id).copied());
            if wanted != saved {
                mode.width = wanted.0;
                mode.height = wanted.1;
                mode.refresh_hz = f64::from(wanted.2) / 1000.;
                changed = true;
            }
        }
        changed
    }
}

fn owns_timing(settings: &Settings, upright: Timing) -> bool {
    let Some(held) = settings.held else {
        return false;
    };
    let (original, applied) = settings.mode.unwrap_or((held, held));
    crate::display_recovery::restore_mode_needed(
        settings.mode_requested,
        upright,
        applied,
        settings.mode_from.unwrap_or(original),
    )
}

/// A manual edit supersedes both the desktop to restore and the timing
/// to defend against Windows recall. Commit the new baseline before CCD.
fn adopt_manual(
    settings: &mut Settings,
    observed: Timing,
    save: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if !owns_timing(settings, observed) {
        save()?;
        settings.held = Some(observed);
        settings.mode = None;
        settings.mode_requested = false;
        settings.mode_from = None;
    }
    Ok(())
}

/// Only an immediate change from a timing we owned can be attributed to
/// this layout. A later observation may already be a user's edit.
fn verify_timing(
    settings: &mut Settings,
    before: Timing,
    rollback: bool,
    mut probe: impl FnMut() -> Result<Observation>,
    mut journal: impl FnMut(Timing, Timing, Option<Timing>) -> Result<()>,
    set: impl FnOnce(Timing, Timing) -> Result<()>,
) -> Result<()> {
    let Some(held) = settings.held else {
        return Ok(());
    };
    let (turn, now) = probe().or_else(|_| probe()).map_err(|error| {
        error.context("layout timing uncertain; leaving subsequent display changes alone")
    })?;
    if timing_matches_exact(before, before_turn(now, turn)) {
        return Ok(());
    }
    anyhow::ensure!(
        owns_timing(settings, before),
        "layout changed a manually selected timing; ownership uncertain"
    );
    let Some(wanted) = recalled(Some(held), turn, now).filter(|_| !rollback) else {
        return observe_layout_mode(settings, held, now, turn, |before, actual| {
            journal(before, actual, None)
        });
    };
    note_recalled_mode(settings, held, now, turn);
    let (_, applied) = apply_physical_mode(
        settings,
        (turn, now),
        wanted,
        journal,
        || set(now, wanted),
        probe,
    )?;
    applied
}

/// Windows already changed the timing during the layout. Even if the next
/// journal write fails and forbids a repair, that change is ours to undo.
fn note_recalled_mode(
    settings: &mut Settings,
    held: Timing,
    now: Timing,
    turn: Option<(u32, u32)>,
) {
    let original = settings.mode.map_or(held, |(previous, _)| previous);
    settings.mode = Some((original, before_turn(now, turn)));
    settings.mode_requested = false;
    settings.mode_from = None;
}

/// Acquisition and layout repair both journal before the write and read back even
/// on failure. Windows can accept the resolution alone or substitute another rate.
/// The stream target stays fixed, but teardown must compare against the latest result.
/// On takeover, the desktop to restore and the mode just observed can differ.
/// Keep both in the recorded orientation in case the write loses the display.
fn apply_physical_mode(
    settings: &mut Settings,
    (turn, current): Observation,
    wanted: Timing,
    mut journal: impl FnMut(Timing, Timing, Option<Timing>) -> Result<()>,
    set: impl FnOnce() -> Result<()>,
    read: impl FnOnce() -> Result<Observation>,
) -> Result<(Timing, Result<()>)> {
    let from = before_turn(current, turn);
    let original = settings.mode.map_or(from, |(previous, _)| previous);
    let requested = before_turn(wanted, turn);
    journal(original, requested, Some(from))?;
    settings.mode_from = (from != original).then_some(from);
    settings.mode = Some((original, requested));
    settings.mode_requested = true;
    let applied = set();
    // The write itself can turn the display. Record in the lease's orientation
    // and report in the request's orientation for nominal refresh matching.
    let (after, actual) = read()?;
    let upright = before_turn(actual, after);
    settings.mode = Some((original, upright));
    settings.mode_requested = false;
    settings.mode_from = None;
    journal(original, upright, None)?;
    Ok((before_turn(upright, turn), applied))
}
/// Take a stream's part in a physical display's rotation or scale: change it
/// when the stream is its sole user, and record (original, applied) for
/// teardown. The original is one an earlier stream left, when the lease
/// took it over ([`still_left`]), else `current`. True when it changed.
fn lease_setting<T: PartialEq + Copy>(
    users: usize,
    slot: &mut Option<(T, T)>,
    current: T,
    requested: T,
    mut journal: impl FnMut(T, T) -> Result<()>,
    set: impl FnOnce(T) -> Result<()>,
) -> Result<bool> {
    if plan(users, None, &current, &requested) == Plan::Keep {
        return Ok(false);
    }
    let recorded = *slot;
    journal(current, requested)?;
    let original = recorded.map_or(current, |(original, _)| original);
    *slot = Some((original, requested));
    if let Err(error) = set(requested) {
        // Refused over an earlier change: the display keeps that one, and teardown and
        // recovery must find it to put the original back.
        if let Some((_, applied)) = recorded {
            *slot = recorded;
            journal(applied, applied)?;
        }
        return Err(error);
    }
    Ok(true)
}
/// A display's rotation, as `DISPLAYCONFIG_ROTATION` (1 upright to 4, 270°).
pub(crate) fn rotation(id: &str) -> Result<u32> {
    Topology::query()?
        .rotations()
        .remove(id)
        .context("display is not active, so it has no rotation")
}
/// Turn one display, leaving the others as they are.
pub(crate) fn set_rotation(id: &str, rotation: u32) -> Result<()> {
    Topology::query()?.set_rotations(&std::collections::BTreeMap::from([(
        id.to_owned(),
        rotation,
    )]))
}
/// The rotation in degrees and the desktop size of the display a physical
/// stream on `output` gets, as [`Guard`] chooses it: read before the lease, so
/// the stream can ask for its mode in the shape the display has before it turns.
pub fn stream_display_rotation(output: &str) -> Result<(u16, (u32, u32))> {
    let choices = monitors()?;
    let chosen = choose(&choices, output).context("display unavailable")?;
    let rotation = rotation(&chosen.device_id)?;
    let desktop = mode(&chosen.display_name)?;
    Ok((
        butterpollo_media_policy::display_policy::rotation_degrees(rotation)
            .context("Windows reports an unknown display rotation")?,
        (desktop.dmPelsWidth, desktop.dmPelsHeight),
    ))
}
/// The physical display a stream on `output` streams: the one it names, or
/// without a name the primary one.
fn choose<'a>(choices: &'a [Monitor], output: &str) -> Option<&'a Monitor> {
    choices.iter().find(|d| d.matches(output)).or_else(|| {
        if output.is_empty() {
            choices
                .iter()
                .find(|d| d.primary)
                .or_else(|| choices.first())
        } else {
            None
        }
    })
}
/// Take a stream's part in a display's HDR: change it when the stream is
/// its sole user and the display can, and record what teardown restores.
/// `left`: what an earlier stream left ([`still_left`]), whose original wins
/// over the current state.
/// False when Windows refused the change: the stream goes on with the display
/// as it is, and capture tells an HDR stream's device that it gets SDR.
fn lease_hdr(
    settings: &mut Settings,
    chosen: &Monitor,
    requested: Option<bool>,
    left: Option<(bool, bool)>,
    mut journal: impl FnMut(bool, bool) -> Result<()>,
    set: impl FnOnce(&Monitor, bool) -> Result<()>,
) -> Result<bool> {
    match hdr_action(chosen.hdr_supported, chosen.hdr_enabled, requested) {
        HdrAction::Keep => tracing::debug!(
            output = %chosen.display_name,
            hdr = chosen.hdr_enabled,
            "HDR stays as the display has it"
        ),
        HdrAction::Skip => tracing::warn!(
            output = %chosen.display_name,
            "Display does not support HDR; capturing SDR content even if the wire stream is HDR. Use an HDR virtual display or disable HDR in the client"
        ),
        HdrAction::Set(enabled) => {
            let applied = settings.color.as_ref().map(|(_, _, applied)| applied);
            if plan(settings.users, applied, &chosen.hdr_enabled, &enabled) == Plan::Change {
                let on = hdr_switch(chosen);
                let previous = left.map_or(on, |(original, _)| original);
                // The person's own setting, which a fullscreen game only holds back, is
                // waited for but not the stream's to undo.
                if left.is_some() || on != enabled {
                    journal(on, enabled)?;
                    settings.color = Some((chosen.clone(), previous, enabled));
                }
                let result = set(chosen, enabled);
                match &result {
                    Ok(()) if enabled => tracing::info!(
                        output = %chosen.display_name,
                        previous,
                        "turned HDR on for the stream"
                    ),
                    Ok(()) => tracing::info!(
                        output = %chosen.display_name,
                        previous,
                        "turned HDR off for the stream"
                    ),
                    Err(error) => {
                        if left.is_some() {
                            // The display keeps what the earlier stream left on it: teardown
                            // must find that state to put the original back.
                            settings.color = Some((chosen.clone(), previous, on));
                            journal(on, on)?;
                        }
                        tracing::warn!(
                            output = %chosen.display_name,
                            previous,
                            applied = enabled,
                            error = %format!("{error:#}"),
                            "could not change HDR for the stream; it starts with the display as it is, an HDR stream in SDR"
                        );
                    }
                }
                // Kept for teardown: Windows can still have the request.
                return Ok(result.is_ok());
            }
            tracing::warn!(
                output = %chosen.display_name,
                hdr = chosen.hdr_enabled,
                "Another stream uses this display; keeping its HDR state. Use a separate virtual display or match the other stream HDR setting"
            );
        }
    }
    if settings.color.is_none() {
        settings.color = left.map(|(previous, applied)| (chosen.clone(), previous, applied));
    }
    Ok(true)
}
/// Change the HDR state of a display a stream leases already, while it streams: to `requested`,
/// or without one back to what the display had before its streams. Only its sole stream changes
/// it, and teardown still restores the state from before the streams. False when the display is
/// left as it is although it has another state.
fn switch_hdr(
    settings: &mut Settings,
    chosen: &Monitor,
    requested: Option<bool>,
    journal: impl Fn(bool, bool) -> Result<()>,
    set: impl FnOnce(&Monitor, bool) -> Result<()>,
) -> Result<bool> {
    let before = settings.color.clone();
    let original = before.as_ref().map(|(_, previous, _)| *previous);
    match hdr_action(
        chosen.hdr_supported,
        chosen.hdr_enabled,
        requested.or(original),
    ) {
        HdrAction::Keep => Ok(true),
        HdrAction::Skip => {
            tracing::warn!(output = %chosen.display_name, "the display does not support HDR; it stays in SDR");
            Ok(false)
        }
        HdrAction::Set(_) if settings.users > 1 => {
            tracing::warn!(output = %chosen.display_name, hdr = chosen.hdr_enabled, "another stream uses this display; keeping its HDR state");
            Ok(false)
        }
        HdrAction::Set(enabled) => {
            let on = hdr_switch(chosen);
            // As in `lease_hdr`: the person's own setting is not the stream's to undo.
            let changes = before.is_some() || on != enabled;
            if changes {
                journal(on, enabled)?;
                settings.color = Some((chosen.clone(), original.unwrap_or(on), enabled));
            }
            if let Err(error) = set(chosen, enabled) {
                if changes {
                    // The display went back to the state it had: teardown must find that one.
                    settings.color = before;
                    journal(on, on)?;
                }
                return Err(error);
            }
            tracing::info!(output = %chosen.display_name, hdr = enabled, "changed HDR during the stream");
            Ok(true)
        }
    }
}
/// A disappearing display can prevent teardown after a journal error. Retry
/// the last observation while we still have it. An unresolved write already
/// has its source and target on disk and must not become an observation.
fn finish_journal(
    settings: &Settings,
    restored: bool,
    release: impl FnOnce() -> Result<()>,
    record: impl FnOnce(Timing, Timing) -> Result<()>,
) -> Result<()> {
    if restored {
        release()
    } else if settings.held.is_some()
        && !settings.mode_requested
        && let Some((original, actual)) = settings.mode
    {
        record(original, actual)
    } else {
        Ok(())
    }
}
/// Undo what a display's streams changed. False when its journal entry must
/// stay: a physical display that is gone gets its settings back when it
/// returns (Windows remembers them per display), and recovery retries a
/// failed restore.
#[allow(clippy::too_many_arguments)] // One restore step per leased setting, so tests can stand in for each.
fn restore_settings(
    settings: &Settings,
    identity: &str,
    output: &str,
    is_virtual: bool,
    now: Option<&[Monitor]>,
    set_hdr: impl FnOnce(&Monitor, bool) -> Result<()>,
    restore_mode: impl FnOnce(Timing, Timing) -> Result<()>,
    restore_rotation: impl FnOnce(u32, u32) -> Result<()>,
    restore_scale: impl FnOnce(u32, u32) -> Result<()>,
) -> bool {
    let mut restored = true;
    let present = now.is_some_and(|all| all.iter().any(|m| m.device_id == identity));
    let changed = settings.color.is_some()
        || settings.mode.is_some()
        || settings.rotation.is_some()
        || settings.scale.is_some();
    if !present && !is_virtual && changed {
        restored = false;
        tracing::info!(output = %output, "display is gone; its settings are restored when it returns");
    }
    if let Some((monitor, previous, applied)) = &settings.color
        && let Some(now) = now
        && let Err(e) = restore_hdr(monitor, *previous, *applied, now, set_hdr)
    {
        restored = false;
        tracing::warn!(output = %output, error=%e,"HDR restoration failed");
    }
    // A display that is gone is not turned or scaled: it gets those back when
    // it returns. The rotation goes first, since the mode applied was
    // recorded in the shape the display had before it turned.
    if let Some((previous, applied)) = settings.rotation
        && present
        && let Err(e) = restore_rotation(previous, applied)
    {
        restored = false;
        tracing::warn!(error=%format!("{e:#}"),"display rotation restoration failed");
    }
    if let Some((previous, applied)) = settings.mode
        && present
        && let Err(e) = restore_mode(previous, applied)
    {
        restored = false;
        tracing::warn!(error=%e,"display mode restoration failed");
    }
    if let Some((previous, applied)) = settings.scale
        && present
        && let Err(e) = restore_scale(previous, applied)
    {
        restored = false;
        tracing::warn!(error=%format!("{e:#}"),"display scale restoration failed");
    }
    restored
}
/// Compare in the recorded orientation, then restore in the orientation
/// Windows currently shows. A mode lease never grants a rotation lease.
fn restore_target(
    (turn, now): Observation,
    previous: Timing,
    applied: Timing,
    requested: bool,
    from: Option<Timing>,
) -> Option<Timing> {
    crate::display_recovery::restore_mode_needed(
        requested,
        before_turn(now, turn),
        applied,
        from.unwrap_or(previous),
    )
    .then(|| before_turn(previous, turn))
}

pub(crate) fn restore_recorded_mode(
    identity: &str,
    previous: Timing,
    applied: Timing,
    requested: bool,
    from: Option<Timing>,
    reference: Option<u32>,
) -> Result<Option<Timing>> {
    let observed = super::modes::observed_timing(identity, reference)?;
    let Some(target) = restore_target(observed, previous, applied, requested, from) else {
        // A pending layout still needs this manual mode in the recorded orientation.
        return Ok(Some(before_turn(observed.1, observed.0)));
    };
    Topology::set_mode_rate_exact(
        identity,
        target.0,
        target.1,
        butterpollo_media_policy::framegen::Rate(target.2),
    )?;
    Ok(None)
}

#[cfg(test)]
mod tests;
