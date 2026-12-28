//! Physical display activation lease before capture or mode configuration.

use super::State;
use crate::display::{Snapshot, Topology};
use anyhow::{Result, bail};
use butterpollo_media_policy::topology::Node;
use std::sync::{Mutex, OnceLock};

/// Activate a selected, connected physical target before capture or mode changes.
/// This lease is independent of the later primary/exclusive arrangement.
pub struct Activation;
pub(super) fn activation_state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(Mutex::default)
}
impl Activation {
    /// Whether [`Self::acquire`] would switch `output` on: it is not among the monitors in use.
    pub fn switches_on(output: &str) -> bool {
        !output.is_empty()
            && !Topology::query().is_ok_and(|in_use| {
                in_use
                    .available_basic_monitors()
                    .iter()
                    .any(|monitor| monitor.matches(output))
            })
    }
    pub fn acquire(output: &str) -> Result<Option<Self>> {
        if output.is_empty() {
            return Ok(None);
        }
        let mut state = crate::lock_unpoisoned(activation_state());
        let available = Topology::query_all()?.available_basic_monitors();
        let target = available
            .iter()
            .find(|monitor| monitor.matches(output))
            .ok_or_else(|| anyhow::anyhow!("selected display is not connected"))?;
        if state.users != 0 && state.key == target.device_id {
            state.users += 1;
            return Ok(Some(Self));
        }
        let current = Snapshot::capture()?;
        let pending = if state.users == 0 {
            crate::display_recovery::pending_activation()?
        } else {
            None
        };
        let target_active = current
            .nodes
            .iter()
            .any(|node| node.device_id == target.device_id && node.active);
        if target_active {
            // Adopt a pending crashed/deferred activation of this display instead of
            // returning `None` and letting background recovery switch it off mid-stream.
            if let Some((pending_before, _)) = pending
                && !pending_before
                    .nodes
                    .iter()
                    .any(|node| node.device_id == target.device_id && node.active)
            {
                let applied = current.nodes;
                crate::display_recovery::activation(Some((
                    pending_before.clone(),
                    applied.clone(),
                )))?;
                state.before = Some(pending_before);
                state.applied = applied;
                state.key = target.device_id.clone();
                state.users = 1;
                return Ok(Some(Self));
            }
            return Ok(None);
        }
        if state.users != 0 {
            bail!("another stream owns a different display activation");
        }
        let was_pending = pending.is_some();
        let before = pending
            .map(|(pending_before, _)| pending_before)
            .unwrap_or_else(|| current.clone());
        let mut ids: Vec<_> = current
            .nodes
            .iter()
            .filter(|node| node.active)
            .map(|node| node.device_id.clone())
            .collect();
        ids.push(target.device_id.clone());
        // Record the original layout before allowing Windows to activate a target.
        crate::display_recovery::activation(Some((before.clone(), vec![])))?;
        let applied = (|| -> Result<Vec<Node>> {
            Topology::set_active(&ids)?;
            Topology::query()?.nodes()
        })();
        let applied = match applied {
            Ok(applied) => applied,
            Err(error) => {
                before.restore()?;
                if !was_pending || before.displays_connected() {
                    crate::display_recovery::activation(None)?;
                }
                return Err(error);
            }
        };
        if let Err(error) =
            crate::display_recovery::activation(Some((before.clone(), applied.clone())))
        {
            before.restore()?;
            if !was_pending || before.displays_connected() {
                crate::display_recovery::activation(None)?;
            }
            return Err(error);
        }
        state.before = Some(before);
        state.applied = applied;
        state.key = target.device_id.clone();
        state.users = 1;
        Ok(Some(Self))
    }
}
fn release_activation(
    state: &mut State,
    mut restore: impl FnMut(&Snapshot, &[Node]) -> Result<()>,
    mut record: impl FnMut(Option<(Snapshot, Vec<Node>)>) -> Result<()>,
    mut pause: impl FnMut(),
) {
    let mut restored = Ok(());
    for attempt in 0..3 {
        restored = (|| -> Result<()> {
            if let Some(before) = &state.before {
                let writes = Topology::layout_writes();
                if let Err(error) = restore(before, &state.applied) {
                    let partial_write = Topology::layout_writes() != writes
                        || crate::display::restore_was_refused(&error);
                    if partial_write && !state.applied.is_empty() {
                        // A partial restore moved displays off `applied`; later retries
                        // (including background recovery once the missing display returns)
                        // must restore `before` instead of treating the shifted layout as
                        // user-edited and clearing the activation journal.
                        state.applied.clear();
                        if let Err(journal_error) = record(Some((before.clone(), Vec::new()))) {
                            tracing::warn!(
                                error = %format!("{journal_error:#}"),
                                "could not update display activation journal after partial restore"
                            );
                        }
                    }
                    return Err(error);
                }
            }
            record(None)
        })();
        if restored.is_ok() || attempt == 2 {
            break;
        }
        pause();
    }
    if restored.is_err() {
        restored = crate::display::over_if_refused(restored).and_then(|()| record(None));
    }
    if let Err(error) = restored {
        tracing::warn!(%error, "display activation restoration remains pending");
    }
    state.before = None;
    state.applied.clear();
    state.key.clear();
}

impl Drop for Activation {
    fn drop(&mut self) {
        let mut state = crate::lock_unpoisoned(activation_state());
        state.users -= 1;
        if state.users != 0 {
            return;
        }
        release_activation(
            &mut state,
            super::restore_activation,
            crate::display_recovery::activation,
            || std::thread::sleep(std::time::Duration::from_millis(100)),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::RecoveryListing;
    use butterpollo_media_policy::topology::{Kind, Mode, Position};

    fn test_node(id: &str, active: bool, primary: bool, x: i32, y: i32) -> Node {
        Node {
            id: id.into(),
            label: id.into(),
            kind: Kind::Physical,
            active,
            primary,
            device_id: id.into(),
            desired_position: Position { x, y },
            mode: Mode {
                width: 1920,
                height: 1080,
                refresh_hz: 120.0,
            },
        }
    }

    fn test_snapshot(nodes: Vec<Node>) -> Snapshot {
        Snapshot {
            version: 1,
            nodes,
            hdr: Default::default(),
            clone_groups: Default::default(),
            scale: Default::default(),
            rotation: Default::default(),
            sources: Default::default(),
        }
    }

    #[test]
    fn a_monitor_in_use_is_not_switched_on() {
        assert!(!Activation::switches_on(""));
        assert!(Activation::switches_on("no such monitor"));
        // Whatever this PC shows, if anything.
        for monitor in Topology::query()
            .map(|in_use| in_use.available_basic_monitors())
            .unwrap_or_default()
        {
            assert!(!Activation::switches_on(&monitor.device_id));
        }
    }

    #[test]
    fn partial_restore_in_activation_drop_clears_applied_and_keeps_journal_on_incomplete_retry() {
        let before = test_snapshot(vec![
            test_node("hisense", true, false, 0, -1080),
            test_node("odyssey", true, true, 0, 0),
        ]);
        let applied = vec![
            test_node("hisense", true, false, 0, -1080),
            test_node("odyssey", true, true, 0, 0),
            test_node("tv", true, false, 1920, 0),
        ];
        let mut state = State {
            users: 0,
            key: "tv".into(),
            before: Some(before.clone()),
            applied: applied.clone(),
            ..Default::default()
        };

        let odyssey_mon = crate::display::monitor("odyssey", 1, true);
        let hisense_mon = crate::display::monitor("hisense", 1, false);
        let incomplete_odyssey = RecoveryListing {
            monitors: vec![odyssey_mon.clone()],
            complete: false,
        };
        let complete_both = RecoveryListing {
            monitors: vec![hisense_mon, odyssey_mon],
            complete: true,
        };

        // Case 1: attempt 0 partially restores (shifting Odyssey and switching off TV)
        // while HISENSE is unreadable, and attempts 1..=2 still see the incomplete listing.
        // Retries must NOT clear the activation journal; instead the journal is updated
        // with empty `applied` and preserved for background recovery.
        let mut current_nodes = applied.clone();
        let mut known_right = false;
        let mut partial_writes = 0usize;
        let mut journal: Option<(Snapshot, Vec<Node>)> = Some((before.clone(), applied.clone()));
        let mut journal_updates = 0usize;
        let mut pauses = 0usize;

        release_activation(
            &mut state,
            |before, applied| {
                let nodes_now = current_nodes.clone();
                let right = known_right;
                super::super::restore_activation_with(
                    before,
                    applied,
                    &nodes_now,
                    &incomplete_odyssey,
                    &incomplete_odyssey,
                    || {
                        before.restore_excluding_with(
                            &[],
                            &incomplete_odyssey,
                            &incomplete_odyssey,
                            |_| right,
                            |ids, _| {
                                assert_eq!(ids, ["odyssey"]);
                                Topology::note_layout_write_for_test();
                                partial_writes += 1;
                                current_nodes = vec![test_node("odyssey", true, false, 1920, 0)];
                                known_right = true;
                                Ok(())
                            },
                            |_| panic!("incomplete listing must not take complete path"),
                        )
                    },
                )
            },
            |entry| {
                journal_updates += 1;
                journal = entry;
                Ok(())
            },
            || pauses += 1,
        );

        assert_eq!(partial_writes, 1);
        assert_eq!(pauses, 2);
        assert_eq!(journal_updates, 1);
        let (_, saved_applied) = journal
            .as_ref()
            .expect("activation journal must remain pending after incomplete partial restore");
        assert!(saved_applied.is_empty());
        assert!(state.before.is_none());
        assert!(state.applied.is_empty());
        assert!(state.key.is_empty());

        // Case 2: attempt 0 partially restores and shifts Odyssey; by attempt 1 HISENSE
        // becomes identifiable again while Odyssey still sits at the shifted position.
        // Because attempt 0 cleared `state.applied`, attempt 1 must restore `before`
        // completely and clear the journal rather than treating the shift as user-edited.
        let mut state = State {
            users: 0,
            key: "tv".into(),
            before: Some(before.clone()),
            applied: applied.clone(),
            ..Default::default()
        };
        let mut current_nodes = applied.clone();
        let mut attempt = 0usize;
        let mut partial_writes = 0usize;
        let mut full_writes = 0usize;
        let mut journal: Option<(Snapshot, Vec<Node>)> = Some((before.clone(), applied));
        let mut pauses = 0usize;

        release_activation(
            &mut state,
            |before, applied| {
                let listing = if attempt == 0 {
                    &incomplete_odyssey
                } else {
                    &complete_both
                };
                let nodes_now = current_nodes.clone();
                attempt += 1;
                super::super::restore_activation_with(
                    before,
                    applied,
                    &nodes_now,
                    listing,
                    listing,
                    || {
                        before.restore_excluding_with(
                            &[],
                            listing,
                            listing,
                            |_| false,
                            |ids, _| {
                                assert_eq!(ids, ["odyssey"]);
                                Topology::note_layout_write_for_test();
                                partial_writes += 1;
                                current_nodes = vec![
                                    test_node("hisense", true, true, 0, 0),
                                    test_node("odyssey", true, false, 1920, 0),
                                ];
                                Ok(())
                            },
                            |ids| {
                                assert_eq!(ids, ["hisense", "odyssey"]);
                                full_writes += 1;
                                Ok(())
                            },
                        )
                    },
                )
            },
            |entry| {
                journal = entry;
                Ok(())
            },
            || pauses += 1,
        );

        assert_eq!(partial_writes, 1);
        assert_eq!(full_writes, 1);
        assert_eq!(pauses, 1);
        assert!(journal.is_none());
    }
}
