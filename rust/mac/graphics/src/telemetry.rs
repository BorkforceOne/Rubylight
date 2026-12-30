//! Hardware telemetry isn't available on macOS yet.

use serde::Serialize;
use std::collections::BTreeMap;

pub use butterpollo_config::config::HARDWARE_METRICS as METRICS;

#[derive(Clone, Debug, Default, Serialize)]
pub struct Sample {
    pub cpu: BTreeMap<String, f64>,
    pub gpus: Vec<GpuSample>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct GpuSample {
    pub id: i32,
    pub name: String,
    pub metrics: BTreeMap<String, f64>,
}

/// Apple Silicon uses unified memory without a separate dedicated VRAM budget.
pub fn card_memory() -> Vec<(u64, u64)> {
    Vec::new()
}

pub struct Collector(());
// Its owner ends it by dropping it, as on the other systems.
impl Drop for Collector {
    fn drop(&mut self) {}
}

impl Collector {
    pub fn new(_selected: &[String]) -> Self {
        Self(())
    }

    pub fn sample(&mut self) -> Sample {
        Sample::default()
    }
}
