//! The desktop's displays as a whole, read through CoreGraphics.

use super::Monitor;
use crate::cg::{self, DisplayInfo};
use anyhow::{Context, Result, bail};
use butterpollo_media_policy::{
    framegen::Rate,
    topology::{Kind, Mode as NodeMode, Node, Position},
};
use std::collections::BTreeMap;

/// The displays that are on, or with [`Self::query_all`] every connected one.
#[derive(Clone)]
pub struct Topology {
    displays: Vec<DisplayInfo>,
}

pub(crate) fn node_of(monitor: &Monitor) -> Node {
    let info = &monitor.info;
    Node {
        id: monitor.device_id.clone(),
        label: monitor.friendly_name.clone(),
        kind: if monitor.is_rubylight() {
            Kind::Client
        } else {
            Kind::Physical
        },
        active: info.active,
        primary: info.primary,
        desired_position: Position {
            x: info.x,
            y: info.y,
        },
        mode: NodeMode {
            width: info.logical_width,
            height: info.logical_height,
            refresh_hz: f64::from(info.refresh_mhz) / 1000.0,
        },
        device_id: monitor.device_id.clone(),
    }
}

impl Topology {
    pub fn query() -> Result<Self> {
        Ok(Self {
            displays: cg::query_displays(false)?,
        })
    }

    pub fn query_all() -> Result<Self> {
        Ok(Self {
            displays: cg::query_displays(true)?,
        })
    }

    pub fn monitors(&self) -> Vec<Monitor> {
        self.displays.iter().cloned().map(Monitor::of).collect()
    }

    pub fn active_monitors_strict(&self) -> Result<Vec<Monitor>> {
        Ok(self
            .monitors()
            .into_iter()
            .filter(|m| m.info.active)
            .collect())
    }

    pub fn nodes(&self) -> Result<Vec<Node>> {
        self.nodes_of_monitors(&self.monitors())
    }

    pub fn nodes_of_monitors(&self, monitors: &[Monitor]) -> Result<Vec<Node>> {
        Ok(monitors.iter().map(node_of).collect())
    }

    pub fn refresh(&self, id: &str) -> Result<Rate> {
        self.monitors()
            .iter()
            .find(|monitor| monitor.matches(id))
            .map(|monitor| Rate(monitor.info.refresh_mhz))
            .with_context(|| format!("the display {id} is not on"))
    }

    pub fn set_positions(&mut self, _positions: &BTreeMap<String, Position>) -> Result<()> {
        bail!("Display arrangement changes aren't available on macOS yet")
    }

    pub fn set_active(_ids: &[String]) -> Result<()> {
        bail!("Display arrangement changes aren't available on macOS yet")
    }

    /// Nothing to save separately; arrangement changes aren't applied on macOS yet.
    pub fn save_current() -> Result<()> {
        Ok(())
    }
}

/// The displays that are on.
pub fn monitors() -> Result<Vec<Monitor>> {
    Ok(Topology::query()?.monitors())
}

/// A stream asks this and [`shown_primary`] several times a second.
pub fn active_displays() -> Result<usize> {
    Ok(cg::shown_displays()?.len())
}

/// Whether `hint` names the primary display; `None` when it is not on.
pub fn shown_primary(hint: &str) -> Result<Option<bool>> {
    Ok(cg::shown_displays()?
        .iter()
        .find(|display| display.matches(hint))
        .map(|display| display.primary))
}

pub fn apply_layout(_nodes: &[Node]) -> Result<()> {
    bail!("Display arrangement changes aren't available on macOS yet")
}

/// Nothing was moved, so restoring positions is a no-op.
pub fn restore_positions() -> Result<()> {
    Ok(())
}

pub fn edid_refresh(_hint: &str, _targets: &[u32]) -> Result<serde_json::Value> {
    bail!("EDID refresh queries aren't available on macOS yet")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topology_and_monitors_agree_with_coregraphics() {
        let topology = Topology::query().unwrap();
        let listed = monitors().unwrap();
        assert_eq!(topology.monitors().len(), listed.len());
        assert_eq!(active_displays().unwrap(), listed.len());
        assert_eq!(shown_primary("display-65520").unwrap(), None);
        let nodes = topology.nodes().unwrap();
        assert_eq!(nodes.len(), listed.len());
        for (monitor, node) in listed.iter().zip(&nodes) {
            assert_eq!(monitor.device_id, node.device_id);
            assert_eq!(monitor.primary, node.primary);
            assert!(monitor.matches(&monitor.display_name));
            assert!(monitor.matches(&monitor.device_id));
            assert!(monitor.matches(&monitor.monitor_device_path));
            assert_eq!(monitor.is_rubylight(), matches!(node.kind, Kind::Client));
            let geom = super::super::geometry(monitor).unwrap();
            assert_eq!((geom.x, geom.y), monitor.position());
            assert_eq!((geom.width, geom.height), monitor.pixel_size());
            assert_eq!(geom.scale, Some(monitor.scale_percent()));
            let mode = super::super::mode(&monitor.display_name).unwrap();
            assert_eq!((mode.dmPelsWidth, mode.dmPelsHeight), monitor.pixel_size());
            for name in [
                &monitor.display_name,
                &monitor.monitor_device_path,
                &monitor.device_id,
            ] {
                assert_eq!(shown_primary(name).unwrap(), Some(monitor.primary));
            }
        }
    }
}
