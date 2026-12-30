//! KWin's displays through `kde_output_management_v2`: one connection for each question, and
//! one configuration for each change, which KWin applies as a whole.
use super::protocol::{
    device::{
        kde_output_device_mode_v2::{self as device_mode, KdeOutputDeviceModeV2},
        kde_output_device_registry_v2::{self as device_registry, KdeOutputDeviceRegistryV2},
        kde_output_device_v2::{self as device, KdeOutputDeviceV2},
    },
    management::{
        kde_mode_list_v2::KdeModeListV2,
        kde_output_configuration_v2::{self as configuration, KdeOutputConfigurationV2},
        kde_output_management_v2::KdeOutputManagementV2,
    },
    order::kde_output_order_v1::{self as order, KdeOutputOrderV1},
};
use crate::heads::{APPLY, Change, Head, Mode, nearest};
use anyhow::{Context, Result, bail, ensure};
use std::{sync::OnceLock, time::Instant};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum, delegate_noop,
    event_created_child,
    protocol::wl_registry::{self, WlRegistry},
};

/// The first version that takes an order of displays: Plasma 5.27's.
const NEEDED: u32 = 3;
/// The first version with modes of one's own, and where a display says its place in the order.
const MODES: u32 = 18;
const MANAGEMENT: u32 = 22;
const DEVICE: u32 = 26;
/// The first version that takes a mode's whole timing.
const EXACT: u32 = 22;

#[derive(Default)]
struct Listed {
    head: Head,
    modes: Vec<(KdeOutputDeviceModeV2, Mode, bool)>,
    current: Option<KdeOutputDeviceModeV2>,
    priority: u32,
    custom: bool,
    hdr: bool,
    gone: bool,
}
#[derive(Default)]
struct Outputs {
    manager: Option<KdeOutputManagementV2>,
    /// Newer versions list the displays through this object, older ones as globals.
    registry: Option<KdeOutputDeviceRegistryV2>,
    globals: Vec<(u32, u32)>,
    /// The displays' names in their order, which older versions send on their own; a later list
    /// follows an earlier one.
    order: Vec<String>,
    listed: Vec<(KdeOutputDeviceV2, Listed)>,
    result: Option<bool>,
    reason: String,
}
impl Outputs {
    fn of(&mut self, device: &KdeOutputDeviceV2) -> &mut Listed {
        let at = self
            .listed
            .iter()
            .position(|(known, _)| known == device)
            .unwrap_or_else(|| {
                self.listed.push((device.clone(), Listed::default()));
                self.listed.len() - 1
            });
        &mut self.listed[at].1
    }
    fn mode(
        &mut self,
        mode: &KdeOutputDeviceModeV2,
    ) -> Option<&mut (KdeOutputDeviceModeV2, Mode, bool)> {
        self.listed
            .iter_mut()
            .flat_map(|(_, listed)| &mut listed.modes)
            .find(|(known, ..)| known == mode)
    }
    /// Which version of the protocol KWin speaks, 0 for none that is enough.
    fn version(&self) -> u32 {
        self.manager.as_ref().map_or(0, Proxy::version)
    }
    fn named(&self, name: &str) -> Result<&(KdeOutputDeviceV2, Listed)> {
        self.listed
            .iter()
            .find(|(_, listed)| listed.head.name == name && !listed.gone)
            .with_context(|| format!("the display {name} is not connected"))
    }
}
impl Dispatch<WlRegistry, ()> for Outputs {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            return;
        };
        if interface == KdeOutputManagementV2::interface().name && enough(version) {
            state.manager = Some(registry.bind(name, version.min(MANAGEMENT), queue, ()));
        } else if interface == KdeOutputDeviceRegistryV2::interface().name {
            state.registry = Some(registry.bind(name, version.min(DEVICE), queue, ()));
        } else if interface == KdeOutputDeviceV2::interface().name {
            state.globals.push((name, version.min(DEVICE)));
        } else if interface == KdeOutputOrderV1::interface().name {
            let _: KdeOutputOrderV1 = registry.bind(name, 1, queue, ());
        }
    }
}
impl Dispatch<KdeOutputDeviceRegistryV2, ()> for Outputs {
    fn event(
        state: &mut Self,
        _: &KdeOutputDeviceRegistryV2,
        event: device_registry::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let device_registry::Event::Output { output } = event {
            state.of(&output);
        }
    }
    event_created_child!(Outputs, KdeOutputDeviceRegistryV2, [
        device_registry::EVT_OUTPUT_OPCODE => (KdeOutputDeviceV2, ()),
    ]);
}
impl Dispatch<KdeOutputDeviceV2, ()> for Outputs {
    fn event(
        state: &mut Self,
        proxy: &KdeOutputDeviceV2,
        event: device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use device::Event;
        let listed = state.of(proxy);
        let head = &mut listed.head;
        match event {
            Event::Geometry {
                x,
                y,
                make,
                model,
                transform,
                ..
            } => {
                head.position = (x, y);
                head.description = [make.as_str(), model.as_str()].join(" ").trim().to_owned();
                head.make = make;
                head.model = model;
                head.transform = transform as u32;
            }
            Event::CurrentMode { mode } => listed.current = Some(mode),
            Event::Mode { mode } => listed.modes.push((mode, Mode::default(), false)),
            Event::Scale { factor } => head.scale = exact_scale(factor),
            Event::Enabled { enabled } => head.enabled = enabled != 0,
            Event::SerialNumber {
                serialNumber: serial,
            } => head.serial = serial,
            Event::Name { name } => head.name = name,
            Event::Capabilities { flags } => {
                let bits = match flags {
                    WEnum::Value(flags) => flags.bits(),
                    WEnum::Unknown(bits) => bits,
                };
                listed.hdr = bits & device::Capability::HighDynamicRange.bits() != 0;
                listed.custom = bits & device::Capability::CustomModes.bits() != 0;
            }
            Event::HighDynamicRange { hdr_enabled } => head.hdr = Some(hdr_enabled != 0),
            Event::Priority { priority } => listed.priority = priority,
            Event::Removed => listed.gone = true,
            _ => {}
        }
    }
    event_created_child!(Outputs, KdeOutputDeviceV2, [
        device::EVT_MODE_OPCODE => (KdeOutputDeviceModeV2, ()),
    ]);
}
impl Dispatch<KdeOutputDeviceModeV2, ()> for Outputs {
    fn event(
        state: &mut Self,
        proxy: &KdeOutputDeviceModeV2,
        event: device_mode::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if matches!(event, device_mode::Event::Removed) {
            for (_, listed) in &mut state.listed {
                listed.modes.retain(|(known, ..)| known != proxy);
            }
            return;
        }
        let Some((_, mode, preferred)) = state.mode(proxy) else {
            return;
        };
        match event {
            device_mode::Event::Size { width, height } => {
                (mode.width, mode.height) = (width.max(0) as u32, height.max(0) as u32);
            }
            device_mode::Event::Refresh { refresh } => mode.refresh_mhz = refresh.max(0) as u32,
            device_mode::Event::Preferred => *preferred = true,
            _ => {}
        }
    }
}
impl Dispatch<KdeOutputOrderV1, ()> for Outputs {
    fn event(
        state: &mut Self,
        _: &KdeOutputOrderV1,
        event: order::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let order::Event::Output { output_name } = event {
            state.order.push(output_name);
        }
    }
}
impl Dispatch<KdeOutputConfigurationV2, ()> for Outputs {
    fn event(
        state: &mut Self,
        _: &KdeOutputConfigurationV2,
        event: configuration::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            configuration::Event::Applied => state.result = Some(true),
            configuration::Event::Failed => state.result = Some(false),
            configuration::Event::FailureReason { reason } => state.reason = reason,
        }
    }
}
delegate_noop!(Outputs: KdeOutputManagementV2);
delegate_noop!(Outputs: KdeModeListV2);

struct Session {
    outputs: Outputs,
    events: EventQueue<Outputs>,
}
impl Session {
    fn open() -> Result<Self> {
        let connection = crate::connect()?;
        let mut events = connection.new_event_queue();
        let queue = events.handle();
        let registry = connection.display().get_registry(&queue, ());
        let mut outputs = Outputs::default();
        events.roundtrip(&mut outputs)?;
        if outputs.registry.is_none() {
            for (name, version) in std::mem::take(&mut outputs.globals) {
                let device: KdeOutputDeviceV2 = registry.bind(name, version, &queue, ());
                outputs.of(&device);
            }
        }
        // The displays' own events follow their announcement.
        events.roundtrip(&mut outputs)?;
        events.roundtrip(&mut outputs)?;
        if !own_modes(outputs.version()) {
            for (_, listed) in &mut outputs.listed {
                let named = |name: &String| *name == listed.head.name;
                let place = outputs.order.iter().rposition(named);
                listed.priority = place.map_or(u32::MAX, |place| place as u32);
            }
        }
        Ok(Self { outputs, events })
    }
    fn configure(
        &mut self,
        change: impl FnOnce(&Outputs, &KdeOutputConfigurationV2, &QueueHandle<Outputs>) -> Result<()>,
    ) -> Result<()> {
        let queue = self.events.handle();
        let manager = self
            .outputs
            .manager
            .clone()
            .context("KWin does not offer kde_output_management_v2")?;
        let configuration = manager.create_configuration(&queue, ());
        if let Err(error) = change(&self.outputs, &configuration, &queue) {
            configuration.destroy();
            return Err(error);
        }
        self.outputs.result = None;
        self.outputs.reason.clear();
        configuration.apply();
        let end = Instant::now() + APPLY;
        let result = loop {
            self.events.roundtrip(&mut self.outputs)?;
            if let Some(result) = self.outputs.result {
                break result;
            }
            ensure!(Instant::now() < end, "KWin did not answer in time");
        };
        configuration.destroy();
        ensure!(
            result,
            "KWin refused the display layout: {}",
            self.outputs.reason
        );
        Ok(())
    }
}

fn version() -> u32 {
    static VERSION: OnceLock<u32> = OnceLock::new();
    if !crate::is_wayland() {
        return 0;
    }
    // Not remembered while the compositor cannot be reached.
    match VERSION.get() {
        Some(known) => *known,
        None => Session::open().map_or(0, |session| {
            *VERSION.get_or_init(|| session.outputs.version())
        }),
    }
}
fn enough(version: u32) -> bool {
    version >= NEEDED
}
fn own_modes(version: u32) -> bool {
    version >= MODES
}
pub(super) fn available() -> bool {
    enough(version())
}
pub(super) fn takes_modes() -> bool {
    own_modes(version())
}
pub(super) fn heads() -> Result<Vec<Head>> {
    Ok(read(&Session::open()?.outputs))
}
fn read(outputs: &Outputs) -> Vec<Head> {
    let listed = &outputs.listed;
    let first = listed
        .iter()
        .filter(|(_, one)| one.head.enabled && !one.gone)
        .min_by_key(|(_, one)| one.priority)
        .map(|(_, one)| one.head.name.clone());
    listed
        .iter()
        .filter(|(_, one)| !one.gone)
        .map(|(_, one)| {
            let mode = |wanted: &KdeOutputDeviceModeV2| {
                one.modes
                    .iter()
                    .find(|(known, ..)| known == wanted)
                    .map(|(_, mode, _)| *mode)
            };
            Head {
                mode: one.current.as_ref().and_then(mode),
                preferred: one.modes.iter().find(|(.., first)| *first).map(|m| m.1),
                modes: one.modes.iter().map(|(_, mode, _)| *mode).collect(),
                primary: first.as_ref() == Some(&one.head.name),
                hdr: one.head.hdr.filter(|_| one.hdr),
                ..one.head.clone()
            }
        })
        .collect()
}
pub(super) fn apply(plan: &crate::heads::Plan<'_>) -> Result<()> {
    let mut session = Session::open()?;
    let changes = plan(&read(&session.outputs))?;
    if changes.is_empty() {
        return Ok(());
    }
    let changes = changes.as_slice();
    session.configure(|outputs, configuration, _| {
        for change in changes {
            let (device, listed) = outputs.named(&change.name)?;
            if let Some(enabled) = change.enabled {
                configuration.enable(device, i32::from(enabled));
                if !enabled {
                    continue;
                }
            }
            if let Some(wanted) = change.mode {
                let modes: Vec<Mode> = listed.modes.iter().map(|(_, mode, _)| *mode).collect();
                let found = nearest(&modes, wanted)
                    .and_then(|found| listed.modes.iter().find(|(_, mode, _)| *mode == found));
                let Some((mode, ..)) = found else {
                    bail!(
                        "{} has no mode {}x{}",
                        change.name,
                        wanted.width,
                        wanted.height
                    );
                };
                configuration.mode(device, mode);
            }
            if let Some((x, y)) = change.position {
                configuration.position(device, x, y);
            }
            if let Some(scale) = change.scale {
                configuration.scale(device, scale);
            }
            if let Some(turn) = change.transform {
                configuration.transform(device, turn as i32);
            }
            if let Some(hdr) = change.hdr {
                ensure!(listed.hdr, "KWin shows no HDR on {}", change.name);
                configuration.set_high_dynamic_range(device, u32::from(hdr));
                configuration.set_wide_color_gamut(device, u32::from(hdr));
            }
        }
        if arranges(outputs.version(), changes) {
            let all: Vec<_> = outputs.listed.iter().filter(|(_, one)| !one.gone).collect();
            let known: Vec<_> = all
                .iter()
                .map(|(_, one)| (&one.head, one.priority))
                .collect();
            for (place, at) in (1..).zip(order(&known, changes)) {
                configuration.set_priority(&all[at].0, place);
            }
        }
        Ok(())
    })
}
/// Whether a change brings the order of the displays. KWin before Plasma 6.6 tells the desktop's
/// panels and wallpapers of displays that come and go only when a configuration has one.
fn arranges(version: u32, changes: &[Change]) -> bool {
    !own_modes(version) || changes.iter().any(|change| change.primary == Some(true))
}
/// The displays, by their number in `known`, in the order they get: the one that is to be primary
/// first, then as they were. KWin takes an order only with every display named and no gap among
/// those that are on after the change, so the others go last.
fn order(known: &[(&Head, u32)], changes: &[Change]) -> Vec<usize> {
    let mut all: Vec<usize> = (0..known.len()).collect();
    all.sort_by_key(|at| {
        let (head, priority) = known[*at];
        let change = changes.iter().find(|change| change.name == head.name);
        let on = change.and_then(|c| c.enabled).unwrap_or(head.enabled);
        let first = change.is_some_and(|change| change.primary == Some(true));
        (!on, !first, priority)
    });
    all
}
pub(super) fn add_mode(name: &str, wanted: Mode) -> Result<()> {
    let mut session = Session::open()?;
    session.configure(|outputs, configuration, queue| {
        let (device, listed) = outputs.named(name)?;
        ensure!(listed.custom, "KWin takes no modes for {name}");
        let manager = outputs
            .manager
            .as_ref()
            .context("KWin's protocol is gone")?;
        let modes = manager.create_mode_list(queue, ());
        if modes.version() >= EXACT {
            // No cable carries it: a blank of any length does, and the clock gives the exact rate.
            let (across, down) = (wanted.width + 160, wanted.height + 40);
            let pixels = u64::from(across) * u64::from(down) * u64::from(wanted.refresh_mhz);
            modes.add_cvt(
                u32::try_from((pixels + 500_000) / 1_000_000)?,
                wanted.width,
                wanted.width + 48,
                wanted.width + 80,
                across,
                0,
                wanted.height,
                wanted.height + 3,
                wanted.height + 8,
                down,
                0,
                0,
            );
        } else {
            modes.set_resolution(wanted.width, wanted.height);
            modes.set_refresh_rate(wanted.refresh_mhz);
            modes.set_reduced_blanking(1);
            modes.add_mode();
        }
        configuration.set_custom_modes(device, &modes);
        modes.destroy();
        Ok(())
    })
}
/// The scale KWin means. It keeps multiples of 1/120 and sends 1/256 steps, so 1.1 arrives as
/// 1.1015625, which would make a 4K display 5 pixels too narrow and the next one overlap it.
fn exact_scale(sent: f64) -> f64 {
    (sent * 120.).round() / 120.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_new_primary_display_goes_first_and_those_that_are_off_last() {
        let head = |name: &str, enabled| Head {
            name: name.into(),
            enabled,
            ..Default::default()
        };
        let [left, main, tv] = [("DP-1", true), ("DP-2", true), ("HDMI-A-1", false)]
            .map(|(name, enabled)| head(name, enabled));
        // KWin lists them in the order they came; a display without a place has the last one.
        let known = [(&tv, u32::MAX), (&left, 2), (&main, 1)];
        let names = |changes: &[Change]| {
            let order = order(&known, changes).into_iter();
            order
                .map(|at| known[at].0.name.as_str())
                .collect::<Vec<_>>()
        };
        let set = |name, enabled, primary| Change {
            enabled,
            primary,
            ..Change::of(name)
        };
        assert_eq!(names(&[]), ["DP-2", "DP-1", "HDMI-A-1"]);
        assert_eq!(
            names(&[set("DP-1", None, Some(true))]),
            ["DP-1", "DP-2", "HDMI-A-1"]
        );
        // One that goes off leaves its place, and one that comes on takes it.
        assert_eq!(
            names(&[
                set("DP-2", Some(false), None),
                set("HDMI-A-1", Some(true), Some(true)),
            ]),
            ["HDMI-A-1", "DP-1", "DP-2"]
        );
    }
    #[test]
    fn each_plasma_gets_what_its_kwin_takes() {
        // The protocol's version in KWin 5.26, 5.27, 6.5 and 6.6.
        assert_eq!([2, 3, 17, 18].map(enough), [false, true, true, true]);
        assert_eq!([2, 3, 17, 18].map(own_modes), [false, false, false, true]);
        // Without an order an older one leaves the panels where they were.
        let moved = [Change {
            position: Some((0, 0)),
            ..Change::of("DP-1")
        }];
        assert!(arranges(17, &moved) && !arranges(18, &moved));
        let primary = [Change {
            primary: Some(true),
            ..Change::of("DP-1")
        }];
        assert!(arranges(18, &primary));
    }

    #[test]
    fn a_scale_survives_the_protocols_rounding() {
        for step in 60..=360 {
            let scale = f64::from(step) / 120.;
            let sent = (scale * 256.).round() / 256.;
            assert_eq!(exact_scale(sent), scale);
        }
        assert_eq!((3840. / exact_scale(1.101_562_5)).round(), 3491.);
    }
}
