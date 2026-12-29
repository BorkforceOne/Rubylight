//! `GET /session/launch-monitors`: the monitors a device can name when it launches, and which apps
//! stream something else than a monitor. Read-only; the launch itself checks the choice again
//! (`display_session::launch_monitor`).
use super::{Failure, Reply, caller, json, require};
use axum::{Extension, extract::State, http::StatusCode};
use butterpollo_media_policy::launch_monitor::Kind;
use butterpollo_session::{native::LAUNCH, state::Client};
use butterpollo_stream::{display_session::launch_monitor, state::Shared, tls::Connection};
use rubylight_native_api::{
    error::ErrorCode,
    launch_monitor::{AppDisplay, LaunchDisplay, LaunchMonitor, LaunchMonitors},
};

/// Whether `client` is told of the monitors it can launch on.
pub(super) fn offered(client: &Client) -> bool {
    launch_monitor::may_choose(client)
}

fn display(kind: Kind) -> LaunchDisplay {
    match kind {
        Kind::Monitor => LaunchDisplay::Monitor,
        Kind::Virtual => LaunchDisplay::Virtual,
        Kind::Fixed => LaunchDisplay::Fixed,
    }
}

pub async fn list(State(h): State<Shared>, Extension(c): Extension<Connection>) -> Reply {
    let client = caller(&h, &c)?;
    require(&client, LAUNCH, "Launch apps")?;
    if !offered(&client) {
        return Err(Failure::new(
            ErrorCode::PermissionRequired,
            "Turn on Keyboard for this device in the Rubylight console.",
        )
        .into());
    }
    let offer = tokio::task::spawn_blocking(move || launch_monitor::offer(&h, &client))
        .await
        .map_err(|error| Failure::internal("list the monitors for a launch", error))?
        .map_err(|error| {
            tracing::warn!(error = %format!("{error:#}"), "native API: the monitors for a launch could not be read");
            Failure::new(
                ErrorCode::TemporarilyUnavailable,
                "The PC's monitors could not be read right now.",
            )
        })?;
    let response = LaunchMonitors {
        monitors: offer
            .monitors
            .into_iter()
            .map(|monitor| LaunchMonitor {
                index: monitor.index,
                id: monitor.shown.id,
                name: monitor.shown.name,
                friendly_name: monitor.shown.friendly_name,
                width: monitor.shown.width,
                height: monitor.shown.height,
                refresh_millihz: monitor.shown.refresh_millihz,
                primary: monitor.shown.primary,
            })
            .collect(),
        display: display(offer.kind),
        apps: offer
            .apps
            .into_iter()
            .map(|(app_id, kind)| AppDisplay {
                app_id,
                display: display(kind),
            })
            .collect(),
    };
    Ok(json(StatusCode::OK, &response))
}
