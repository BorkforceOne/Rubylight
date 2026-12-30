//! Unprivileged CPU and GPU load, sampled by the host's telemetry worker.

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

const CPU: &str = "cpu_usage_percent";
const GPU: &str = "gpu_usage_percent";
type Ticks = [u32; libc::HOST_CPU_LOAD_INFO_COUNT as usize];

unsafe extern "C" {
    fn mach_host_self() -> libc::mach_port_t;
    static mach_task_self_: libc::mach_port_t;
    fn mach_port_deallocate(
        task: libc::mach_port_t,
        name: libc::mach_port_t,
    ) -> libc::kern_return_t;
}

fn ticks() -> Option<Ticks> {
    let mut ticks = Ticks::default();
    let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
    // SAFETY: HOST_CPU_LOAD_INFO writes four natural_t counters to this array.
    // Balance the host send right even when the query fails.
    let status = unsafe {
        let host = mach_host_self();
        let status = libc::host_statistics(
            host,
            libc::HOST_CPU_LOAD_INFO,
            ticks.as_mut_ptr().cast(),
            &mut count,
        );
        mach_port_deallocate(mach_task_self_, host);
        status
    };
    (status == libc::KERN_SUCCESS && count == libc::HOST_CPU_LOAD_INFO_COUNT).then_some(ticks)
}

fn usage(before: Ticks, after: Ticks) -> Option<f64> {
    let diff: [f64; 4] = std::array::from_fn(|i| f64::from(after[i].wrapping_sub(before[i])));
    let total: f64 = diff.iter().sum();
    (total > 0.).then(|| 100. * (total - diff[libc::CPU_STATE_IDLE as usize]) / total)
}

pub struct Collector {
    cpu: bool,
    previous: Option<Ticks>,
    gpu: Option<String>,
}

impl Collector {
    pub fn new(selected: &[String]) -> Self {
        let wanted = |key| selected.is_empty() || selected.iter().any(|name| name == key);
        let cpu = wanted(CPU);
        Self {
            cpu,
            previous: cpu.then(ticks).flatten(),
            gpu: wanted(GPU).then(crate::host_diag::gpu_name).flatten(),
        }
    }

    pub fn sample(&mut self) -> Sample {
        let mut sample = Sample::default();
        if self.cpu
            && let Some(now) = ticks()
            && let Some(last) = self.previous.replace(now)
            && let Some(percent) = usage(last, now)
        {
            sample.cpu.insert(CPU.into(), percent);
        }
        if let Some(name) = &self.gpu
            && let Some(percent) = crate::host_diag::gpu_usage()
        {
            sample.gpus.push(GpuSample {
                id: 0,
                name: name.clone(),
                metrics: BTreeMap::from([(GPU.into(), percent)]),
            });
        }
        sample
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cpu_load_counts_rollover_and_ignores_empty_intervals() {
        assert_eq!(usage([0; 4], [0; 4]), None);
        assert_eq!(usage([u32::MAX, 0, 0, 0], [0, 2, 6, 1]), Some(40.));
        let sample = Collector::new(&["gpu_power_w".into()]).sample();
        assert!(sample.gpus.is_empty() && sample.cpu.is_empty());
    }
    #[test]
    #[allow(clippy::print_stdout)]
    fn mac_supplies_unprivileged_load_counters() {
        let mut collector = Collector::new(&[]);
        std::thread::sleep(std::time::Duration::from_millis(100));
        let sample = collector.sample();
        println!("Mac hardware counters: {sample:?}");
        assert!((0.0..=100.0).contains(&sample.cpu[CPU]));
    }
}
