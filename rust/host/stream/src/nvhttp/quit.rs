//! `/cancel` and what else ends streams: who may close the running app, and what a quit means for a co-op player.

use super::*;
use std::sync::PoisonError;

/// Also said while a device that pressed Continue here is about to take the game.
pub(super) const QUIT_REFUSED: &str =
    "This game belongs to another device. Quit it there or on the PC, or try again in a moment.";

/// A remote session, private compositor or Continue Here claim protects the
/// owner's game. The `cancel` request answers this with a 403.
pub fn terminate_refused(h: &Shared, client: &str) -> bool {
    let Some(game) = remote_game(h) else {
        return false;
    };
    let remote_active = !h.monitors.lock().unwrap().is_empty()
        || h.sessions
            .lock()
            .unwrap()
            .active
            .values()
            .any(|s| !s.stopping() && s.launch.role != Role::Stream);
    #[cfg(target_os = "linux")]
    let remote_active = remote_active || butterpollo_win_io::process::gamescope::reserved();
    (remote_active && !same_device(&game.owner, client)) || h.claimed_by_other(client)
}
/// Whether two clients are one device's screens: a quit closes the game of both.
pub fn same_device(a: &str, b: &str) -> bool {
    butterpollo_session::state::device_uuid(a) == butterpollo_session::state::device_uuid(b)
}
/// Unplug the controllers that streams which ended still park, except those in `kept`, and wait
/// until XInput shows them gone: so a new Nucleus Co-op session's players take the first free
/// slots (#56), and a background game reads none but its own. `kept` always has a pending
/// launch's controllers, which Nightjar prepares before its stream takes them, and a running
/// stream's, which its control stream takes only at its first input (or never, when its injector
/// failed); a superseded or ended stream is stopping or gone. Nothing to do, and XInput isn't
/// read, when nothing is parked.
pub(crate) fn release_parked_pads(
    h: &Shared,
    kept: &std::collections::BTreeSet<String>,
) -> Result<()> {
    use butterpollo_win_io::nucleus::pads;
    if !h.controller_sessions.parked(kept) {
        return Ok(());
    }
    let release = || {
        h.controller_sessions
            .release_parked(pads::RETIRE_TIMEOUT, kept)
    };
    #[cfg(windows)]
    return pads::released(&mut pads::System::open()?, release);
    // evdev and UHID have no numbered XInput slots to wait for.
    #[cfg(target_os = "linux")]
    release().map(|_| ())
}
/// A Nucleus Co-op player's quit (Moonlight's cancel, WebRTC's stop-host-session): its own
/// streams end, never the other players' or the host's app, and its slot is kept for the grace
/// period; its private background session ends with it unless only `disconnect`ing. A client
/// whose background stream already ended (Moonlight and Nightjar end the stream before they quit)
/// still ends that session with a `vacated` quit when it streams nothing else and owns no host
/// app, which its quit would then mean (#56); WebRTC's stop and switch, which may return to that
/// game, never do. `None` when `client` streams nothing of Nucleus's and ends no such session,
/// else the ids of the streams it stopped. The caller holds `launch_transition`.
fn quit_nucleus_player(
    h: &Shared,
    client: &str,
    disconnect: bool,
    vacated: bool,
) -> Option<Vec<String>> {
    let (canceled, ids, seats) = {
        let mut sessions = h.sessions.lock().unwrap();
        let mine = |l: &Launch| l.role == Role::Stream && l.client.uuid == client;
        let streams: Vec<_> = sessions
            .pending
            .values()
            .chain(sessions.active.values().map(|s| &s.launch))
            .filter(|l| mine(l))
            .collect();
        let seats: Vec<_> = streams.iter().filter_map(|l| l.nucleus).collect();
        if seats.is_empty() {
            let streams_other = !streams.is_empty();
            drop(sessions);
            return (vacated && !disconnect && !streams_other)
                .then(|| quit_vacated_background(h, client))
                .flatten();
        }
        let ids: Vec<_> = sessions
            .active
            .values()
            .filter(|s| mine(&s.launch))
            .map(|s| s.launch.id.clone())
            .collect();
        (sessions.stop_role(Role::Stream, Some(client)), ids, seats)
    };
    drop(canceled);
    let listed = h.nucleus.sessions();
    for seat in seats {
        let background = listed.iter().any(|listed| {
            listed.session.id == seat.session
                && listed.session.kind == butterpollo_session::nucleus::coop::Kind::Background
        });
        if background && !disconnect {
            tracing::info!(
                client,
                session = seat.session,
                "a quit ends the device's background stream"
            );
            h.nucleus.end(seat.session);
        }
    }
    Some(ids)
}
/// The quit of a client that streams nothing: it ends the background stream it stepped away
/// from, unless it owns the host's app, which Moonlight shows it as running and so quits. No
/// stream is left to stop.
pub(super) fn quit_vacated_background(h: &Shared, client: &str) -> Option<Vec<String>> {
    if remote_game(h).is_some_and(|game| same_device(&game.owner, client)) {
        return None;
    }
    let session = h.nucleus.background_of(client)?;
    tracing::info!(
        client,
        session,
        "a quit ends the device's background stream, whose stream had already ended"
    );
    h.nucleus.end(session);
    Some(Vec::new())
}
/// The native End session, Close game (or Disconnect, `disconnect`) of a Nucleus Co-op player,
/// who owns no host session: [`quit_nucleus_player`], waiting up to five seconds for its streams.
/// Or of a background game in its own Windows session ([`quit_isolated_game`]).
/// False when it did nothing; `Busy` while a launch holds the launch lock, as the session's own
/// actions answer.
pub fn quit_nucleus_stream(
    h: &Shared,
    client: &str,
    disconnect: bool,
) -> Result<bool, butterpollo_session::session_state::Refusal> {
    if quit_isolated_game(h, client, disconnect) {
        return Ok(true);
    }
    let _transition = h.transition()?;
    let Some(ids) = quit_nucleus_player(h, client, disconnect, true) else {
        return Ok(false);
    };
    if !wait_for_teardown(&h.sessions, &ids, Duration::from_secs(5)) {
        tracing::warn!(client, "a co-op player's streams did not stop within 5 s");
    }
    Ok(true)
}
/// What `stop_streams` did.
#[derive(Debug, PartialEq, Eq)]
pub enum StopStreams {
    Stopped,
    /// The client may not terminate the app (see `terminate_refused`); nothing was stopped.
    Refused,
    /// A stream worker outlived the wait.
    TimedOut,
}
/// The quit of a device whose game runs in a Windows session of its own, also after its stream
/// ended: that game closes, or only its stream with `disconnect`, and nothing on the PC's desktop
/// does. False when the device has no such game or means another stream or app of its own. The
/// caller doesn't hold `launch_transition`: closing the session takes long, and others go on.
fn quit_isolated_game(h: &Shared, client: &str, disconnect: bool) -> bool {
    let Some(games) = h.background_games.get() else {
        return false;
    };
    let mut sessions = h.sessions.lock().unwrap_or_else(PoisonError::into_inner);
    let (mut isolated, mut other) = (false, false);
    let running = sessions.active.values().filter(|s| !s.stopping());
    for launch in sessions.pending.values().chain(running.map(|s| &s.launch)) {
        if launch.role == Role::Stream && launch.client.uuid == client {
            *(if launch.isolated {
                &mut isolated
            } else {
                &mut other
            }) = true;
        }
    }
    let canceled = sessions.stop_isolated(client);
    drop(sessions);
    drop(canceled);
    if disconnect || isolated {
        if isolated && !disconnect {
            games.quit(client);
        }
        return isolated;
    }
    !other
        && !remote_game(h).is_some_and(|game| same_device(&game.owner, client))
        && games.quit(client)
}

/// Stop every non-Nucleus host stream, and the running app with them when `terminate_app` names
/// the client asking. Remote Monitor, InputOnly, and Nucleus Co-op/background sessions stay.
pub fn stop_streams(h: &Shared, terminate_app: Option<&str>) -> StopStreams {
    if let Some(client) = terminate_app {
        return stop_streams_for(h, client, true);
    }
    let _transition = h.launch_transition.lock().unwrap();
    stop_host_streams_locked(h, None)
}

fn has_active_nucleus_stream(h: &Shared, client: &str) -> bool {
    let sessions = h.sessions.lock().unwrap();
    sessions
        .pending
        .values()
        .chain(sessions.active.values().map(|s| &s.launch))
        .any(|l| l.role == Role::Stream && l.client.uuid == client && l.nucleus.is_some())
}

fn switch_refused(h: &Shared, client: &str, stop_app: bool) -> bool {
    if stop_app {
        return terminate_refused(h, client);
    }
    // A browser switch stops GameStream before it attempts the new launch.
    // Don't evict the owner or their admitted guests for an incompatible switch.
    #[cfg(target_os = "linux")]
    if butterpollo_win_io::process::gamescope::reserved()
        && (terminate_refused(h, client)
            || h.sessions.lock().unwrap().held_by_other(
                Role::Stream,
                butterpollo_session::session::Transport::GameStream,
                client,
            ))
    {
        return true;
    }
    let sessions = h.sessions.lock().unwrap();
    sessions.held_by_other(
        Role::Stream,
        butterpollo_session::session::Transport::WebRtc,
        client,
    )
}

/// Stop streams on behalf of `client` (WebRTC `switch-session` with `stop_app = false` or `true`,
/// and `stop-host-session` with `stop_app = true`). Always enforces Nucleus player scoping,
/// `terminate_refused` (game owner / Remote Monitor / Continue Here claim), and WebRTC stream
/// exclusivity on non-terminating switches, while leaving concurrent Nucleus Co-op/background,
/// Remote Monitor, and InputOnly sessions untouched.
pub fn stop_streams_for(h: &Shared, client: &str, stop_app: bool) -> StopStreams {
    if !has_active_nucleus_stream(h, client) && switch_refused(h, client, stop_app) {
        return StopStreams::Refused;
    }
    h.stop_launch(|device| same_device(device, client));
    let _transition = h.launch_transition.lock().unwrap();
    if let Some(ids) = quit_nucleus_player(h, client, false, false) {
        return if wait_for_teardown(&h.sessions, &ids, Duration::from_secs(10)) {
            StopStreams::Stopped
        } else {
            StopStreams::TimedOut
        };
    }
    if switch_refused(h, client, stop_app) {
        return StopStreams::Refused;
    }
    if stop_app {
        // While the stream a move waited for still runs: see `Host::stop_app`.
        h.settle_move();
    }
    stop_host_streams_locked(h, stop_app.then_some(client))
}

fn stop_host_streams_locked(h: &Shared, stop_app_for: Option<&str>) -> StopStreams {
    let (canceled, ids) = {
        let mut sessions = h.sessions.lock().unwrap();
        // The host streams `stop_host_streams` ends, and the teardowns already under way.
        let ids: Vec<String> = sessions
            .active
            .values()
            .filter(|s| s.launch.role == Role::Stream && !s.launch.runs_apart())
            .map(|s| s.launch.id.clone())
            .chain(sessions.teardown.keys().cloned())
            .collect();
        (sessions.stop_host_streams(), ids)
    };
    drop(canceled);
    if let Some(client) = stop_app_for {
        h.stop_app(AppStop::WebRtc(client));
    }
    if wait_for_teardown(&h.sessions, &ids, Duration::from_secs(10)) {
        StopStreams::Stopped
    } else {
        StopStreams::TimedOut
    }
}

pub(super) async fn cancel(
    State(h): State<Shared>,
    Extension(connection): Extension<Connection>,
) -> Response {
    // Stopping waits for the app to exit and runs its undo commands.
    blocking(move || cancel_app(h, connection)).await
}
fn cancel_app(h: Shared, connection: Connection) -> Response {
    let client = match authenticated(&h, &connection, 1 << 26) {
        Ok(client) => client,
        Err(e) => return xml(401, &[], Some(e.to_string())),
    };
    if !has_active_nucleus_stream(&h, &client.uuid)
        && remote_game(&h).is_some()
        && terminate_refused(&h, &client.uuid)
    {
        return xml(403, &[("cancel", "0".into())], Some(QUIT_REFUSED.into()));
    }
    // A Quit during the device's own launch stops that launch instead of waiting for it.
    h.stop_launch(|device| same_device(device, &client.uuid));
    if quit_isolated_game(&h, &client.uuid, false) {
        return xml(200, &[("cancel", "1".into())], None);
    }
    let _transition = h.launch_transition.lock().unwrap();
    if quit_nucleus_player(&h, &client.uuid, false, true).is_some() {
        return xml(200, &[("cancel", "1".into())], None);
    }
    if remote_game(&h).is_none() {
        return xml(200, &[("cancel", "1".into())], None);
    }
    if terminate_refused(&h, &client.uuid) {
        return xml(403, &[("cancel", "0".into())], Some(QUIT_REFUSED.into()));
    }
    // While the stream a move waited for still runs: see `Host::stop_app`.
    h.settle_move();
    let canceled = h.sessions.lock().unwrap().stop_host_streams();
    drop(canceled);
    h.stop_app(AppStop::Cancel(&client.uuid));
    xml(200, &[("cancel", "1".into())], None)
}
