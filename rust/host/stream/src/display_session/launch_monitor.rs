//! The monitor a launch names for its stream (`rlLaunchMonitor`): what the PC offers a device, and
//! which monitor its stream is prepared on.
//!
//! The choice belongs to one launch. It never decides between a virtual display and a monitor,
//! never changes a setting, and a launch whose monitor is gone streams what it would have without
//! one, with a warning that says so.
use super::policy::{client_display, display_is_fixed, virtual_display_mode};
use super::virtual_dd::{display_output_override, virtual_display_request};
use crate::pc_access;
use crate::state::{Launch, Shared};
use anyhow::Result;
use butterpollo_config::config::Config;
use butterpollo_input_policy::input::KEYBOARD_PERMISSION;
use butterpollo_media_policy::app_window;
use butterpollo_media_policy::launch_monitor::{self as policy, Kind, Monitor, Prepared, Shown};
use butterpollo_session::{
    session::Role,
    state::{App, Client, LAUNCH_APPS},
};
use butterpollo_win_display::display;
use rubylight_native_api::launch_monitor::LAUNCH_OPTION;
use rubylight_protocol::launch_warning::LAUNCH_MONITOR_UNAVAILABLE;

/// Said to a device whose stream shows the host's choice because its own is off.
const MONITOR_IS_OFF: &str = "The monitor chosen for this stream is not on, so the stream shows the PC's usual one. Turn the monitor on, or choose another before you start the stream again.";

/// Whether `client` may name the monitor its stream starts on: as for changing it during the
/// stream, it has to be allowed to launch and to press keys, and be no guest of an invitation.
pub fn may_choose(client: &Client) -> bool {
    client.allows(LAUNCH_APPS)
        && client.allows(KEYBOARD_PERMISSION)
        && butterpollo_session::invites::invited_guest(client).is_none()
}

/// The monitors that are on now and that a launch can name.
fn monitors(h: &Shared) -> Result<Vec<Monitor>> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(fixture) = h.reconnect_fixture() {
        return Ok(policy::selectable(&fixture.launch_monitors.lock().unwrap()));
    }
    #[cfg(not(any(test, feature = "test-support")))]
    let _ = h;
    butterpollo_win_io::input::on_input_desktop(shown).map(|shown| policy::selectable(&shown))
}

/// The displays that are on. Capture knows their sizes and which of them it can read; the
/// topology knows the monitors behind them.
fn shown() -> Result<Vec<Shown>> {
    let on = butterpollo_win_graphics::capture::displays()?;
    let topology = display::Topology::query()?;
    Ok(topology
        .monitors()
        .into_iter()
        .filter_map(|monitor| {
            let seen = on
                .iter()
                .find(|d| d.display_name.eq_ignore_ascii_case(&monitor.display_name))?;
            Some(Shown {
                refresh_millihz: topology.refresh(&monitor.device_id).map_or(0, |r| r.0),
                width: seen.width,
                height: seen.height,
                primary: seen.primary,
                own: monitor.is_rubylight(),
                id: monitor.device_id,
                name: monitor.display_name,
                friendly_name: monitor.friendly_name,
            })
        })
        .collect())
}

/// Whether the settings stream something a device cannot change for one launch: a window, a
/// background desktop, a game's own compositor, or the one display Steam arranges.
fn is_fixed(launch: &Launch, app: Option<&App>, config: &Config) -> bool {
    #[cfg(target_os = "linux")]
    if app.is_some_and(|app| crate::gamescope::private(app, config)) {
        return true;
    }
    #[cfg(not(target_os = "linux"))]
    let _ = app;
    pc_access::leaves_pc_alone(launch, config)
        || super::window_capture(config)
        || app_window::wants_window(config.get(app_window::SETTING, ""))
        || display_is_fixed(false)
}

/// What a device is offered before it launches.
pub struct Offer {
    pub monitors: Vec<Monitor>,
    /// What most launches stream that leave the display to the host.
    pub kind: Kind,
    /// The apps for which that is something else, by their ids.
    pub apps: Vec<(u32, Kind)>,
}

/// The monitors `client` can name, and what each app streams when it names none.
pub fn offer(h: &Shared, client: &Client) -> Result<Offer> {
    let monitors = monitors(h)?;
    let ids: Vec<u32> = h.apps.read().unwrap().iter().map(App::id).collect();
    let kind_of = |app_id: u32| {
        let launch = crate::nvhttp::build_launch(
            std::net::Ipv4Addr::LOCALHOST.into(),
            &Default::default(),
            client.clone(),
            app_id,
            Role::Stream,
            Default::default(),
            0,
        );
        // Settings that can't be read start no stream either.
        crate::stream::effective_config(h, &launch)
            .map_or(Kind::Fixed, |config| kind(h, &launch, &config))
    };
    // No app has this id, so this is what the settings of the PC and the device say.
    let kind = kind_of(0);
    let apps = ids
        .into_iter()
        .map(|id| (id, kind_of(id)))
        .filter(|(_, own)| *own != kind)
        .collect();
    Ok(Offer {
        monitors,
        kind,
        apps,
    })
}

fn kind(h: &Shared, launch: &Launch, config: &Config) -> Kind {
    let app = crate::stream::launch_app(h, launch);
    let app = app.as_ref();
    let mode = virtual_display_mode(config, &launch.client, app, display::virtual_display_os());
    let request = virtual_display_request(
        launch,
        app,
        config,
        client_display(launch),
        false,
        mode,
        display_output_override(launch, app),
    );
    policy::kind(is_fixed(launch, app, config), &request)
}

/// The monitor `launch` names, as its device wrote it.
fn named(launch: &Launch) -> Option<&str> {
    policy::named(launch.options.get(LAUNCH_OPTION).map(String::as_str))
}

/// Whether a kept display serves the monitor `launch` names. Reads the monitors only for a display
/// that was made while its monitor was missing.
pub(super) fn serves(h: &Shared, launch: &Launch, kept: &Prepared) -> bool {
    // A device that may not choose got the host's choice, and keeps it.
    let wanted = named(launch).filter(|_| may_choose(&launch.client));
    kept.serves(wanted, |name| {
        monitors(h).is_ok_and(|all| policy::find(&all, name).is_some())
    })
}

/// Tells the device of `launch`, which takes the display `kept`, that its monitor is still off.
pub(super) fn report(launch: &Launch, kept: &Prepared) {
    if kept.missed {
        launch
            .warnings
            .set(LAUNCH_MONITOR_UNAVAILABLE, MONITOR_IS_OFF);
    }
}

/// The monitor a stream is prepared on because its launch names it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Picked {
    /// `None`: the host's own choice.
    pub(super) output: Option<String>,
    /// What the display then remembers of it.
    pub(super) prepared: Prepared,
}

/// The monitor `launch` names, for a stream that shows one of the PC's monitors.
pub(super) fn pick(h: &Shared, launch: &Launch, app: Option<&App>, config: &Config) -> Picked {
    let Some(wanted) = named(launch) else {
        return Picked::default();
    };
    let client = launch.client.name.as_str();
    if launch.role != Role::Stream
        || launch.guest().is_some()
        || launch.is_guest_room()
        || is_fixed(launch, app, config)
    {
        tracing::info!(%client, monitor = wanted, "this launch cannot choose its monitor; streaming the host's choice");
        return Picked::default();
    }
    let prepared = |missed| Prepared {
        named: Some(wanted.to_owned()),
        missed,
    };
    if !may_choose(&launch.client) {
        tracing::warn!(%client, monitor = wanted, "the device may not choose its monitor; streaming the host's choice");
        launch.warnings.set(LAUNCH_MONITOR_UNAVAILABLE, "This device may not choose the monitor, so the stream shows the PC's usual one. To allow it, turn on Keyboard for this device in the Rubylight console.");
        return Picked::default();
    }
    let all = monitors(h)
        .inspect_err(|error| tracing::warn!(%client, error = %format!("{error:#}"), "the PC's monitors could not be read for a launch that names one"))
        .unwrap_or_default();
    let Some(found) = policy::find(&all, wanted) else {
        tracing::warn!(%client, monitor = wanted, on = ?all.iter().map(|m| &m.shown.id).collect::<Vec<_>>(), "the monitor this launch names is not on; streaming the host's choice");
        let prepared = prepared(true);
        report(launch, &prepared);
        return Picked {
            output: None,
            prepared,
        };
    };
    launch.warnings.clear(LAUNCH_MONITOR_UNAVAILABLE);
    tracing::info!(%client, monitor = %found.shown.name, name = %found.shown.friendly_name, "streaming the monitor this launch names");
    Picked {
        output: Some(found.shown.id.clone()),
        prepared: prepared(false),
    }
}

/// Which monitor the fixture's stream is prepared on, in place of a real display.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn fixture_output(h: &Shared, launch: &Launch) -> Option<String> {
    let config = crate::stream::effective_config(h, launch).ok()?;
    let app = crate::stream::launch_app(h, launch);
    if kind(h, launch, &config) == Kind::Virtual {
        return None;
    }
    pick(h, launch, app.as_ref(), &config).output
}
