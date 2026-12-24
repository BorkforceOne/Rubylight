//! A headless game owns one fixed capture target, from display preparation to the end of
//! its last stream. The compositor starts with the app, after the display has been prepared.
use crate::state::Launch;
#[cfg(target_os = "linux")]
use crate::state::Shared;
#[cfg(target_os = "linux")]
use butterpollo_win_io::process::gamescope;

pub(crate) fn held(launch: &Launch) -> bool {
    #[cfg(target_os = "linux")]
    return reservation(launch).is_some();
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

#[cfg(target_os = "linux")]
pub(crate) fn reservation(launch: &Launch) -> Option<&gamescope::Reservation> {
    launch.held.as_ref()?.downcast_ref()
}

#[cfg(target_os = "linux")]
pub(crate) enum Request {
    Start,
    Join(gamescope::Reservation),
}

#[cfg(target_os = "linux")]
impl Request {
    pub(crate) fn attach(self, launch: &mut Launch) -> anyhow::Result<()> {
        let reservation = match self {
            Self::Start => gamescope::reserve(launch.app_id)?,
            Self::Join(game) => {
                game.check()?;
                game
            }
        };
        launch.held = Some(std::sync::Arc::new(reservation));
        Ok(())
    }

    fn compatible(&self, launch: &Launch, old: &Launch) -> bool {
        // This device's previous stream will be superseded before display setup.
        if old.client.uuid == launch.client.uuid {
            return old.role == butterpollo_session::session::Role::Stream;
        }
        // Only peers of this very compositor can stay. Don't let a second screen
        // or a transport switch silently replace or reach a different display.
        matches!(self, Self::Join(game) if old.plain_stream()
            && !old.is_guest_room()
            && old.app_id == launch.app_id
            && old.transport == launch.transport
            && !crate::nvhttp::same_device(&old.client.uuid, &launch.client.uuid)
            && reservation(old).is_some_and(|other| game.same(other)))
    }
}

/// Called under the host's launch lock, before superseding a stream or closing any game.
/// Bind joins to the live process, never just the app id or a saved display name.
#[cfg(target_os = "linux")]
pub(crate) fn requested(
    h: &Shared,
    launch: &Launch,
    app: Option<&butterpollo_session::state::App>,
    coop: bool,
    resume: bool,
) -> anyhow::Result<Option<Request>> {
    use anyhow::ensure;
    use butterpollo_session::session::Transport;
    let running = gamescope::reserved();
    if !running && !app.is_some_and(|app| crate::process::app_bool(app, "gamescope", false)) {
        return Ok(None);
    }
    ensure!(
        launch.plain_stream() && !launch.is_guest_room() && !coop,
        "Gamescope needs a separate game stream"
    );
    let request = if running {
        let current = h.current_app.lock().unwrap();
        let Some(app) = current.as_ref().filter(|app| app.id == launch.app_id) else {
            anyhow::bail!("Close the running game before starting a different session");
        };
        // The shared guest gate sets this id only after admission to this
        // generation of the owner's game. The client cannot supply it.
        let admitted = if launch.guest().is_some() {
            resume && launch.transport == Transport::GameStream
        } else {
            crate::nvhttp::same_device(&app.owner, &launch.client.uuid)
        };
        ensure!(admitted, "This Gamescope display belongs to another device");
        let game = app
            .child
            .as_ref()
            .and_then(|child| child.gamescope_reservation())
            .ok_or_else(|| anyhow::anyhow!("The game's display has closed"))?;
        game.check()?;
        Request::Join(game.clone())
    } else {
        ensure!(
            !resume && launch.guest().is_none(),
            "The game's display has closed"
        );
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
        Request::Start
    };
    // A move already stopped the old owner. Common launch teardown waits for
    // these workers before attaching the new stream.
    let sessions = h.sessions.lock().unwrap();
    ensure!(
        sessions
            .pending
            .values()
            .all(|l| !l.live() || request.compatible(launch, l))
            && sessions
                .active
                .values()
                .all(|s| s.stopping() || request.compatible(launch, &s.launch)),
        "End other streams before opening this game's display"
    );
    Ok(Some(request))
}
