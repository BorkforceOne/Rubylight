//! Shared live monitor-switch override state for a switch scope (owner streams,
//! joined peers, and any capture workers they share across reconnects).
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

/// The display a stream was prepared on and its generation, as its lease publishes them.
pub(super) type PreparedTarget = Arc<Mutex<(String, u64)>>;

#[derive(Default)]
struct OverrideState {
    active: Option<(String, u64)>,
    /// The display of the stream that steers this scope, the last one while nobody does. A guest
    /// of a game on the PC's own monitor sees this one, whatever its launch was prepared on.
    leader: Option<PreparedTarget>,
    /// The monitor the last owner had switched to when it left. The guests stay on it, not on the
    /// one that stream was prepared on, until somebody leads again.
    left_on: Option<(String, u64)>,
    /// The last owner left and nobody has led since. An owner whose launch is only being prepared
    /// is attached already, but shows nothing yet.
    left: bool,
    /// Active owner streams bound to this override slot. Shared virtual displays
    /// and app-identity displays can have multiple simultaneous owner streams;
    /// disconnecting or resuming one preserves the live override while another
    /// owner remains active, clearing it only when the last owner leaves.
    active_owners: usize,
}

/// Live monitor override shared across all sessions and capture sources in one
/// switch scope.
#[derive(Default)]
pub struct MonitorOverride {
    state: Mutex<OverrideState>,
    revision: AtomicU64,
}

impl MonitorOverride {
    /// Returns the active overridden display name and its revision, if any.
    pub fn current(&self) -> Option<(String, u64)> {
        self.state.lock().unwrap().active.clone()
    }

    /// What guests see while no override is active: the display its owner's stream was prepared on,
    /// or the monitor that owner left from.
    pub(super) fn leader(&self) -> Option<(String, u64)> {
        let leader = {
            let state = self.state.lock().unwrap();
            if state.left_on.is_some() {
                return state.left_on.clone();
            }
            state.leader.clone()?
        };
        Some(leader.lock().unwrap().clone())
    }

    /// Guests see `display` from now on, while no override is active.
    pub(super) fn lead(&self, display: &PreparedTarget) {
        let mut state = self.state.lock().unwrap();
        state.left = false;
        let returned = state.left_on.take().is_some();
        let another = state
            .leader
            .as_ref()
            .is_none_or(|leader| !Arc::ptr_eq(leader, display));
        if another {
            state.leader = Some(display.clone());
        }
        if returned || another {
            self.revision.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Whoever led this scope is away, until its stream leads again: only its guests may be left.
    pub(super) fn left_alone(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.leader.is_some() && state.left
    }

    /// The leader's display is another one now.
    pub(super) fn leader_moved(&self) {
        self.revision.fetch_add(1, Ordering::AcqRel);
    }

    /// Returns whether an override is currently active.
    pub fn is_set(&self) -> bool {
        self.state.lock().unwrap().active.is_some()
    }

    /// Monotonic revision bumped whenever the override changes.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Registers an active owner stream in this switch scope. When `clear_if_first`
    /// is true and no other owner was active, clears any stale override before the
    /// stream starts; when another owner is already active, preserves its selection.
    pub fn attach_owner(&self, clear_if_first: bool) {
        let mut state = self.state.lock().unwrap();
        let was_idle = state.active_owners == 0;
        state.active_owners = state.active_owners.saturating_add(1);
        if clear_if_first && was_idle && state.active.take().is_some() {
            self.revision.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Unregisters an active owner stream from this switch scope, clearing the
    /// override only when the last active owner leaves. Its guests stay where it was
    /// ([`Self::leader`]), in the same step: no reader sees them on another monitor.
    pub fn detach_owner(&self) {
        let mut state = self.state.lock().unwrap();
        state.active_owners = state.active_owners.saturating_sub(1);
        if state.active_owners > 0 {
            return;
        }
        state.left = true;
        if let Some(shown) = state.active.take() {
            state.left_on = Some(shown);
            self.revision.fetch_add(1, Ordering::AcqRel);
        }
    }

    fn apply_locked(&self, state: &mut OverrideState, display: Option<String>) -> bool {
        let changed = match (
            state.active.as_ref().map(|(d, _)| d.as_str()),
            display.as_deref(),
        ) {
            (Some(cur), Some(next)) => !cur.eq_ignore_ascii_case(next),
            (None, None) => false,
            _ => true,
        };
        if changed {
            let rev = self.revision.fetch_add(1, Ordering::AcqRel) + 1;
            state.active = display.map(|d| (d, rev));
        }
        changed
    }

    /// Sets or clears the override, returning `true` only if it changed.
    pub fn set(&self, display: Option<String>) -> bool {
        let mut state = self.state.lock().unwrap();
        self.apply_locked(&mut state, display)
    }

    /// Sets or clears the override only while at least one active owner remains bound
    /// to this scope. Returns `None` if no active owner remains so an in-flight
    /// monitor switch cannot resurrect an override after the last owner disconnects.
    pub fn set_if_owned(&self, display: Option<String>) -> Option<bool> {
        let mut state = self.state.lock().unwrap();
        if state.active_owners == 0 {
            return None;
        }
        Some(self.apply_locked(&mut state, display))
    }

    /// Clears the override only if it still names `expected` (case-insensitively).
    pub fn clear_if(&self, expected: &str) -> bool {
        let mut state = self.state.lock().unwrap();
        let matches = state
            .active
            .as_ref()
            .is_some_and(|(cur, _)| cur.eq_ignore_ascii_case(expected));
        if matches {
            self.revision.fetch_add(1, Ordering::AcqRel);
            state.active = None;
        }
        matches
    }
}
