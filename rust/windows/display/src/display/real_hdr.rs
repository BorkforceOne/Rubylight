//! Which displays are real ones on a graphics card, and which of those take HDR10: what decides
//! whether the games of `butterpollo_media_policy::hdr_picture` offer HDR. Reads only.
use super::topology::{is_physical_monitor, monitor_edid};
use super::*;
use butterpollo_media_policy::{edid::declares_hdr10, hdr_picture::Screen};

/// Whether a target is a display on a graphics card's own connector: not one of Rubylight's
/// virtual displays, another program's (Windows calls both indirect) or a wireless one.
fn on_a_card(technology: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY, path: &str) -> bool {
    is_physical_monitor(path)
        && ![
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_WIRED,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_VIRTUAL,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST,
        ]
        .contains(&technology)
}

fn technology(
    topology: &Topology,
    monitor: &Monitor,
) -> Option<DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY> {
    topology
        .paths
        .iter()
        .map(|path| &path.targetInfo)
        .find(|target| target.adapterId == monitor.adapter && target.id == monitor.target)
        .map(|target| target.outputTechnology)
}

/// Whether the active display `name` (`\\.\DISPLAY1`) is a real one; `None` while Windows does
/// not list it.
pub fn is_real(name: &str) -> Option<bool> {
    let topology = Topology::query().ok()?;
    let monitors = topology.basic_monitors();
    let monitor = monitors
        .iter()
        .find(|monitor| monitor.display_name.eq_ignore_ascii_case(name))?;
    Some(on_a_card(
        technology(&topology, monitor)?,
        &monitor.monitor_device_path,
    ))
}

/// The connected displays, those a stream switched off included: Windows gives no HDR answer for
/// them, so their EDID does.
pub fn screens() -> Result<Vec<Screen>> {
    let topology = Topology::query_all()?;
    Ok(topology
        .available_monitors()
        .into_iter()
        .map(|monitor| {
            let path = &monitor.monitor_device_path;
            Screen {
                real: technology(&topology, &monitor).is_some_and(|t| on_a_card(t, path)),
                hdr: monitor.hdr_supported || declares_hdr10(&monitor_edid(path)),
                primary: monitor.primary,
                name: if monitor.friendly_name.is_empty() {
                    monitor.display_name.clone()
                } else {
                    monitor.friendly_name.clone()
                },
                id: monitor.device_id,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_display_on_the_cards_own_connector_is_real() {
        let tv = r"\\?\DISPLAY#HEC0030#5&1a2b3c&0&UID4353#{guid}";
        let ours = r"\\?\DISPLAY#RBY0001#1&28a6823a&0&UID258#{guid}";
        assert!(on_a_card(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI, tv));
        assert!(on_a_card(
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL,
            tv
        ));
        assert!(on_a_card(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL, tv));
        assert!(!on_a_card(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI, ours));
        assert!(!on_a_card(
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_VIRTUAL,
            tv
        ));
        assert!(!on_a_card(
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_WIRED,
            tv
        ));
        assert!(!on_a_card(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_MIRACAST, tv));
        assert!(
            !on_a_card(DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI, ""),
            "unknown"
        );
    }
}
