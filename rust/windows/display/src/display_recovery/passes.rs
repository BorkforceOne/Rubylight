//! When recovery stops putting a saved layout back. Each pass switches, turns and moves every
//! monitor, so one that cannot succeed must neither repeat for good nor undo what a person
//! set in the meantime (issue #363).

use crate::display::{Snapshot, restore_was_refused};
use anyhow::Result;
use butterpollo_media_policy::topology::Node;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Passes a display may refuse part of the layout in, such as a mode its driver no longer
/// offers. More than one, as a monitor that is just waking can refuse what it takes later.
pub(super) const REFUSED_PASSES: u32 = 6;

/// Failed passes before a difference counts as a person's. Windows itself still moves
/// displays in the seconds after the first.
const SETTLED_PASSES: u32 = 2;

/// The displays as a pass that failed left them.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Left {
    nodes: Vec<Node>,
    rotation: BTreeMap<String, u32>,
}

impl Left {
    fn of(shown: Snapshot) -> Self {
        Self {
            nodes: shown.nodes,
            rotation: shown.rotation,
        }
    }
}

/// How often a saved layout failed to go back, and what the last failure left.
#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct Passes {
    failed: u32,
    /// Those of them that were a display's refusal.
    #[serde(default)]
    refusals: u32,
    /// The last failure was a refusal: all the rest of the layout is back.
    #[serde(default)]
    refused: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    left: Option<Left>,
}

impl Passes {
    pub(super) fn none(&self) -> bool {
        self.failed == 0
    }

    /// Note what the displays show once every step of a recovery is through.
    pub(super) fn note_left(&mut self, shown: Option<Snapshot>) {
        if !self.none() {
            self.left = shown.map(Left::of);
        }
    }

    /// One pass over a saved layout. `Ok` ends its restoring: the layout is back, a person
    /// changed the displays since the last pass, a display refused its part too often, or
    /// the person asked to `forget` a layout that is back but for what was refused.
    pub(super) fn run(
        &mut self,
        saved: &Snapshot,
        forget: bool,
        shown: impl FnOnce() -> Option<Snapshot>,
        restore: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        if forget && self.refused {
            return Ok(());
        }
        if self.failed >= SETTLED_PASSES
            && let Some(left) = &self.left
            && let Some(now) = shown()
            && changed_by_hand(left, &Left::of(now))
        {
            tracing::info!(
                "the displays were changed since the last try to put a stream's saved layout back; leaving them as they are now"
            );
            return Ok(());
        }
        let Err(error) = restore() else {
            return Ok(());
        };
        if self.none() {
            tracing::info!(rotation = ?saved.rotation, "the saved layout that did not go back completely");
        }
        self.failed = self.failed.saturating_add(1);
        self.refused = restore_was_refused(&error);
        self.refusals = self.refusals.saturating_add(self.refused.into());
        if self.refused && self.refusals >= REFUSED_PASSES {
            tracing::warn!(
                passes = self.failed,
                refusals = self.refusals,
                error = %format!("{error:#}"),
                "a display keeps refusing part of its saved layout; the rest is back, so this is not tried again"
            );
            return Ok(());
        }
        Err(error)
    }
}

/// Whether someone changed the displays: the same ones are on, and one was turned, moved,
/// given another mode or made the main display. A display that left or arrived rearranges the
/// others by itself, so that says nothing. Neither does one that is off now: a monitor that
/// sleeps looks the same, and leaving it dark would be worse than switching it on once more.
fn changed_by_hand(left: &Left, now: &Left) -> bool {
    fn on(layout: &Left) -> BTreeMap<&str, &Node> {
        layout
            .nodes
            .iter()
            .filter(|n| n.active)
            .map(|n| (n.device_id.as_str(), n))
            .collect()
    }
    let (was, is) = (on(left), on(now));
    if !was.keys().eq(is.keys()) {
        return false;
    }
    was.iter().any(|(id, was)| {
        let is = is[id];
        let rate = |n: &Node| (n.mode.refresh_hz * 1000.0).round() as u32;
        (was.mode.width, was.mode.height) != (is.mode.width, is.mode.height)
            || !butterpollo_media_policy::display_policy::refresh_matches_exact(rate(was), rate(is))
            || was.desired_position != is.desired_position
            || was.primary != is.primary
            || left.rotation.get(*id) != now.rotation.get(*id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::anyhow;
    use butterpollo_media_policy::topology::{Kind, Mode, Position};

    fn node(id: &str, x: i32, (width, height): (u32, u32)) -> Node {
        Node {
            id: id.into(),
            device_id: id.into(),
            label: id.into(),
            kind: Kind::Physical,
            active: true,
            primary: x == 0,
            desired_position: Position { x, y: 0 },
            mode: Mode {
                width,
                height,
                refresh_hz: 180.0,
            },
        }
    }

    /// Two monitors, the second in portrait.
    fn shown(rotation: u32) -> Snapshot {
        serde_json::from_value(serde_json::json!({
            "version": 1,
            "nodes": [node("main", 0, (2560, 1440)), node("side", 2560, (1080, 1920))],
            "hdr": {},
            "rotation": {"main": 1, "side": rotation},
        }))
        .unwrap()
    }

    fn refused() -> Result<()> {
        Err(anyhow!(
            "display layout restored except side mode 1404x2496@180.000: Windows refused the requested display mode (-2)"
        ))
    }

    /// Run one pass on displays that show `now`: its result and whether it touched them.
    fn pass(
        passes: &mut Passes,
        now: &Snapshot,
        forget: bool,
        result: Result<()>,
    ) -> (Result<()>, bool) {
        let mut touched = false;
        let ended = passes.run(
            now,
            forget,
            || Some(now.clone()),
            || {
                touched = true;
                result
            },
        );
        (ended, touched)
    }

    #[test]
    fn a_refused_mode_is_not_tried_for_good() {
        let mut passes = Passes::default();
        for _ in 1..REFUSED_PASSES {
            assert!(pass(&mut passes, &shown(2), false, refused()).0.is_err());
            passes.note_left(Some(shown(2)));
        }
        let (ended, touched) = pass(&mut passes, &shown(2), false, refused());
        assert!(touched && ended.is_ok());
    }

    #[test]
    fn a_layout_that_failed_otherwise_stays_pending() {
        let mut passes = Passes::default();
        for _ in 0..REFUSED_PASSES * 3 {
            let failed = Err(anyhow!("cannot restore the display positions"));
            assert!(pass(&mut passes, &shown(2), false, failed).0.is_err());
            passes.note_left(Some(shown(2)));
        }
        // Only refusals count as such, however often it failed before.
        for _ in 1..REFUSED_PASSES {
            assert!(pass(&mut passes, &shown(2), false, refused()).0.is_err());
            passes.note_left(Some(shown(2)));
        }
        assert!(pass(&mut passes, &shown(2), false, refused()).0.is_ok());
    }

    #[test]
    fn a_monitor_someone_turned_stays_turned() {
        for error in [
            "display layout restored except side mode",
            "cannot restore the display positions",
        ] {
            let mut passes = Passes::default();
            for _ in 0..SETTLED_PASSES {
                assert!(
                    pass(&mut passes, &shown(2), false, Err(anyhow!(error)))
                        .0
                        .is_err()
                );
                passes.note_left(Some(shown(2)));
            }
            let mut read: Passes =
                serde_json::from_slice(&serde_json::to_vec(&passes).unwrap()).unwrap();
            let (ended, touched) = pass(&mut read, &shown(4), false, Err(anyhow!(error)));
            assert!(ended.is_ok() && !touched, "{error}");
        }
    }

    #[test]
    fn what_windows_moves_after_the_first_pass_is_put_right() {
        let mut passes = Passes::default();
        assert!(pass(&mut passes, &shown(2), false, refused()).0.is_err());
        passes.note_left(Some(shown(2)));
        let (ended, touched) = pass(&mut passes, &shown(4), false, Ok(()));
        assert!(touched && ended.is_ok());
    }

    #[test]
    fn forgetting_a_layout_leaves_displays_alone_that_have_it_back() {
        let mut passes = Passes::default();
        // Never tried, or failed before the layout was back: one more pass.
        let failed = Err(anyhow!("cannot activate the saved displays"));
        assert!(pass(&mut passes, &shown(2), true, failed).1);
        assert!(pass(&mut passes, &shown(2), true, refused()).1);
        assert!(!pass(&mut passes, &shown(2), true, refused()).1);
    }

    #[test]
    fn only_a_persons_change_counts() {
        let left = Left::of(shown(2));
        let differs = |change: fn(&mut Left)| {
            let mut now = left.clone();
            change(&mut now);
            changed_by_hand(&left, &now)
        };
        assert!(!differs(|_| {}));
        assert!(differs(|l| l.nodes[1].mode.width = 1440));
        assert!(differs(|l| l.nodes[1].mode.refresh_hz = 60.0));
        assert!(differs(|l| l.nodes[1].desired_position.y = 9));
        assert!(differs(|l| l.nodes[1].primary = true));
        // A monitor that is dark, asleep or unplugged, and the other one moved by Windows.
        assert!(!differs(|l| {
            l.nodes[1].active = false;
            l.nodes[0].desired_position.x = 7;
        }));
        assert!(!differs(|l| {
            l.nodes.pop();
            l.nodes[0].desired_position.x = 7;
        }));
        // Another display arrived.
        assert!(!differs(|l| {
            l.nodes[1].desired_position.x = 9000;
            l.nodes.push(node("tv", 5000, (3840, 2160)));
        }));
        // Nothing is on: nobody chose that.
        assert!(!differs(|l| l.nodes.clear()));
    }
}
