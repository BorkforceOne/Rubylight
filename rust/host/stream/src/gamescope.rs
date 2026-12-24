//! A headless game owns one fixed capture target, from display preparation to the end of
//! its last stream. The compositor starts with the app, after the display has been prepared.
use crate::state::Launch;
#[cfg(target_os = "linux")]
use crate::state::Shared;
#[cfg(target_os = "linux")]
use butterpollo_win_io::process::gamescope;

pub(crate) fn held(launch: &Launch) -> bool {
    #[cfg(target_os = "linux")]
    return launch
        .held
        .as_ref()
        .is_some_and(|lease| lease.is::<gamescope::Reservation>());
    #[cfg(not(target_os = "linux"))]
    {
        let _ = launch;
        false
    }
}

/// Validate before saving an edited entry and before preparing the stream.
/// The compositor owns the game's lifetime, including on a launcher handoff.
#[cfg(target_os = "linux")]
pub fn validate_app(app: &butterpollo_session::state::App) -> anyhow::Result<()> {
    use crate::process::app_bool;
    use anyhow::ensure;
    ensure!(!app.cmd.trim().is_empty(), "Gamescope needs a game command");
    ensure!(
        !app_bool(app, "elevated", false),
        "Gamescope runs as the signed-in user"
    );
    ensure!(
        !app_bool(app, "background-stream", false),
        "Turn off background streaming to use Gamescope"
    );
    ensure!(
        !app.extra
            .get("detached")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|commands| commands
                .iter()
                .any(|cmd| cmd.as_str().is_some_and(|line| !line.trim().is_empty()))),
        "Remove detached commands before starting a game in Gamescope"
    );
    Ok(())
}

/// Called under the host's launch lock, before superseding a stream or closing any game.
/// The compositor and its input socket are per host. Never let an unrelated launch use them.
#[cfg(target_os = "linux")]
pub(crate) fn requested(
    h: &Shared,
    launch: &Launch,
    app: Option<&butterpollo_session::state::App>,
    coop: bool,
    resume: bool,
) -> anyhow::Result<bool> {
    use anyhow::ensure;
    use butterpollo_session::session::Role;
    let running = gamescope::current()?;
    let game = running
        .as_ref()
        .is_some_and(|game| game.app_id == launch.app_id);
    let enabled = app.is_some_and(|app| crate::process::app_bool(app, "gamescope", false));
    if !enabled && running.is_none() {
        return Ok(false);
    }
    ensure!(
        launch.role == Role::Stream
            && launch.guest().is_none()
            && !launch.is_guest_room()
            && !coop
            && launch.background != Some(true),
        "Gamescope needs a separate game stream"
    );
    ensure!(
        game || (running.is_none() && !resume),
        "Close the running game before starting a different session"
    );
    if game {
        use butterpollo_session::state::device_uuid;
        ensure!(
            h.current_app
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|app| app.id == launch.app_id
                    && device_uuid(&app.owner) == device_uuid(&launch.client.uuid)),
            "This Gamescope display belongs to another device"
        );
    } else {
        validate_app(app.ok_or_else(|| anyhow::anyhow!("Gamescope needs a game command"))?)?;
        ensure!(
            butterpollo_win_io::process::find_program("gamescope").is_some(),
            "Install Gamescope to start this game"
        );
        ensure!(
            h.current_app
                .lock()
                .unwrap()
                .as_ref()
                .is_none_or(|app| app.id != launch.app_id),
            "Close this game before changing how it starts"
        );
    }
    let sessions = h.sessions.lock().unwrap();
    let other = |old: &Launch| old.client.uuid != launch.client.uuid || old.role != Role::Stream;
    ensure!(
        !sessions.pending.values().any(other)
            && !sessions.active.values().any(|s| other(&s.launch)),
        "End other streams before opening this game's display"
    );
    Ok(true)
}
