//! Local input monitoring stays off without requesting Input Monitoring access.
use anyhow::{Result, bail};
use std::sync::{Arc, atomic::AtomicBool};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawInputPacket {
    Digitizer {
        is_local_device: bool,
    },
    Mouse {
        has_device: bool,
        is_local_device: bool,
        button_flags: u16,
        last_x: i32,
        last_y: i32,
        extra_info: u32,
    },
    Keyboard {
        has_device: bool,
        is_local_device: bool,
        vkey: u16,
        flags: u16,
        extra_info: u32,
    },
}

pub struct RawInputSubscription(std::convert::Infallible);
impl RawInputSubscription {
    pub fn is_healthy(&self) -> bool {
        match self.0 {}
    }
    pub fn is_alive(&self) -> bool {
        match self.0 {}
    }
    pub fn health_flag(&self) -> Arc<AtomicBool> {
        match self.0 {}
    }
    pub fn alive_flag(&self) -> Arc<AtomicBool> {
        match self.0 {}
    }
}
pub struct Watch(std::convert::Infallible);
// Its owner ends it by dropping it, as on the other systems.
impl Drop for Watch {
    fn drop(&mut self) {
        match self.0 {}
    }
}
pub fn subscribe_raw_input(
    _on_packet: impl Fn(RawInputPacket) + Send + Sync + 'static,
) -> Result<RawInputSubscription> {
    bail!("Local input monitoring isn't available on macOS yet")
}
pub fn subscribe_raw_input_monitored(
    _on_packet: impl Fn(RawInputPacket) + Send + Sync + 'static,
    _on_unhealthy: impl Fn() + Send + Sync + 'static,
) -> Result<RawInputSubscription> {
    bail!("Local input monitoring isn't available on macOS yet")
}
pub fn watch_anyone(_on_input: impl Fn() + Send + Sync + 'static) -> Result<RawInputSubscription> {
    bail!("Local input monitoring isn't available on macOS yet")
}
pub fn watch(_on_input: impl Fn() + Send + 'static) -> Result<Watch> {
    bail!("Local input monitoring isn't available on macOS yet")
}
