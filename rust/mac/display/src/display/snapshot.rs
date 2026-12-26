//! A saved layout: which displays are on, where, and with which settings.

use super::{Monitor, Topology};
use anyhow::{Context, Result, bail, ensure};
use butterpollo_media_policy::topology::Node;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u32,
    pub nodes: Vec<Node>,
    pub hdr: BTreeMap<String, bool>,
    #[serde(default)]
    pub clone_groups: Vec<Vec<String>>,
    /// In percent.
    #[serde(default)]
    pub scale: BTreeMap<String, u32>,
    #[serde(default)]
    pub rotation: BTreeMap<String, u32>,
    #[serde(default)]
    pub sources: BTreeMap<String, u32>,
    /// Each display's pixel mode `(width, height, refresh_mhz)`.
    #[serde(default)]
    pub modes: BTreeMap<String, (u32, u32, u32)>,
}

impl Snapshot {
    pub fn read(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Self::decode(&serde_json::from_slice(&bytes)?)
    }

    pub fn decode(value: &serde_json::Value) -> Result<Self> {
        let snapshot: Self = serde_json::from_value(value.clone())?;
        ensure!(
            snapshot.version == 1,
            "unsupported display snapshot version"
        );
        ensure!(!snapshot.nodes.is_empty(), "the display snapshot is empty");
        Ok(snapshot)
    }

    pub fn capture() -> Result<Self> {
        Ok(Self::of(&Topology::query()?.monitors()))
    }

    fn of(monitors: &[Monitor]) -> Self {
        let mut snapshot = Self {
            version: 1,
            nodes: monitors.iter().map(super::node_of).collect(),
            hdr: BTreeMap::new(),
            clone_groups: Vec::new(),
            scale: BTreeMap::new(),
            rotation: BTreeMap::new(),
            sources: BTreeMap::new(),
            modes: BTreeMap::new(),
        };
        for monitor in monitors {
            let id = &monitor.device_id;
            snapshot
                .scale
                .insert(id.clone(), super::modes::percent(monitor.info.scale));
            snapshot
                .rotation
                .insert(id.clone(), u32::from(monitor.info.rotation / 90));
            snapshot.modes.insert(
                id.clone(),
                (
                    monitor.info.pixel_width,
                    monitor.info.pixel_height,
                    monitor.info.refresh_mhz,
                ),
            );
        }
        snapshot
    }

    pub fn restore(&self) -> Result<()> {
        self.restore_excluding(&[])
    }

    /// Whether every display this layout turns on is connected now.
    pub fn displays_connected(&self) -> bool {
        let Ok(all) = Topology::query_all().map(|topology| topology.monitors()) else {
            return false;
        };
        let mut active = self.nodes.iter().filter(|node| node.active).peekable();
        active.peek().is_some()
            && active.all(|node| all.iter().any(|m| m.device_id == node.device_id))
    }

    pub fn restore_excluding(&self, _excluded: &[String]) -> Result<()> {
        bail!("Display layout restoration isn't available on macOS yet")
    }
}
