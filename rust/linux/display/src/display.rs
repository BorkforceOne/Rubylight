//! Displays, their modes and layout, virtual displays and what a stream leases of them.
mod geometry;
mod guard;
mod modes;
mod monitor;
mod resize;
mod retained;
mod settle;
mod snapshot;
mod topology;
mod virtual_display;

pub mod rubylight_vdd;
pub mod self_test;

pub use geometry::{Geometry, Placed, geometry, placed};
pub use guard::{
    DisplayDiagnostics, DisplayStatus, Guard, VirtualWarmState, baseline_nodes, leased_displays,
    stream_display_rotation,
};
pub use modes::{
    DisplayMode, dpi_scale, highest_refresh, largest_scale, mode, output_scale, scale_percent,
    sdr_white_nits, set_dpi_scale, set_hdr, set_mode, timing_matches, timing_matches_exact,
    virtual_scale,
};
pub(crate) use monitor::Identity;
pub use monitor::Monitor;
pub use resize::{ScaleRule, SizeChange};
pub use retained::Retained;
pub use settle::{after_display_commands, off_before_commands};
pub use snapshot::Snapshot;
pub use topology::{
    Topology, active_device_ids, active_displays, apply_layout, edid_refresh, monitors,
    restore_positions, shown_primary,
};
pub(crate) use topology::{change_nodes, node_of};
pub use virtual_display::{
    RenderAdapter, RenderResolver, VirtualDisplay, VirtualOptions, configured_render_adapter_with,
    ensure_virtual_display_available, joinable_mode, virtual_display_available,
    virtual_display_installed, virtual_display_only_refresh, virtual_display_os,
    virtual_display_status, virtual_source, windows_build,
};

/// Width, height and refresh in millihertz.
pub(crate) type Timing = (u32, u32, u32);

/// A display owned by the host cannot supply physical HDR calibration.
pub fn is_real(name: &str) -> Option<bool> {
    monitors()
        .ok()?
        .iter()
        .find(|monitor| monitor.matches(name))
        .map(Monitor::is_known_physical)
}

/// Include connected outputs that were disabled by a stream layout.
pub fn screens() -> anyhow::Result<Vec<butterpollo_media_policy::hdr_picture::Screen>> {
    use butterpollo_media_policy::hdr_picture::Screen;
    Ok(Topology::query_all()?
        .monitors()
        .into_iter()
        .map(|monitor| Screen {
            real: monitor.is_known_physical(),
            hdr: monitor.hdr_supported,
            primary: monitor.primary,
            name: monitor.friendly_name,
            id: monitor.device_id,
        })
        .collect())
}
