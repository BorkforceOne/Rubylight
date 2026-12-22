//! The control stream of a background game in its own Windows session: that
//! game's controller, its rumble and the stream's own reports. Whatever would
//! reach the PC's desktop, clipboard, devices or settings is dropped.

use super::super::*;
use super::haptics::{FEEDBACK_CHANNEL, RUMBLE_DATA, feedback_packets};
use super::input::reliable_direct_input_notice;
use super::peer::ControlPeer;
use super::socket::ControlSocket;
use butterpollo_input_policy::input::{CONTROLLER_PERMISSION, denied_warning, required_permission};
use butterpollo_input_policy::input_policy::Policy;
use butterpollo_session::{direct_input::ReliableInput, workstation::game::pad::Port};

/// Without input for this long, the game's pad lets go of everything.
const SILENCE: Duration = Duration::from_secs(1);

const CONTROLLER_ONLY: &str = "This game runs apart from the PC's desktop and takes one controller. Keyboard, mouse, touch and pen do nothing here.";

/// Where one device's controller goes.
pub(super) struct Seat {
    port: Port,
    rumble: bool,
}

impl Seat {
    fn of(h: &Shared, s: &Session) -> Option<Self> {
        Some(Self {
            port: h.background_games.get()?.port()?,
            rumble: effective_config(h, &s.launch)
                .and_then(|config| Policy::resolve(&config))
                .is_ok_and(|policy| policy.forward_rumble),
        })
    }
}

/// Whether this stream may act on a control message. New ones stay out until
/// somebody decides that they can't reach the PC.
pub(super) fn admits(s: &Session, kind: u16) -> bool {
    use butterpollo_media_policy::{clock_sync, host_timing, statistical_fec};
    match kind {
        // The game's worker can repair a lost frame only with a new keyframe.
        0x0301 => {
            s.request_client_keyframe();
            false
        }
        0x0109 | 0x0200 | 0x0206 | 0x0302 | 0x5502 => true,
        clock_sync::CLOCK_SYNC_MESSAGE_TYPE
        | clock_sync::CAPTURE_CLOCK_REQUEST_MESSAGE_TYPE
        | host_timing::HOST_TIMING_MESSAGE_TYPE
        | statistical_fec::FEC_REPORT_MESSAGE_TYPE => true,
        _ => false,
    }
}

/// Straight to the game's pad. It never waits in the queue that the PC's
/// injector reads.
pub(super) fn input(
    h: &Shared,
    p: &mut ControlPeer,
    s: &Arc<Session>,
    payload: &[u8],
    encrypted: bool,
    legacy_buf: &mut Vec<u8>,
) -> Option<ReliableInput> {
    let event = if encrypted {
        input::decode(payload)
    } else {
        p.legacy
            .open_into(&s.launch.key, payload, legacy_buf)
            .and_then(input::decode)
    }
    .inspect_err(|error| tracing::debug!(%error, "invalid input packet"))
    .ok()?;
    deliver(h, p, s, &event)
}

fn deliver(
    h: &Shared,
    p: &mut ControlPeer,
    s: &Arc<Session>,
    event: &input::Input,
) -> Option<ReliableInput> {
    let permission = required_permission(event);
    if permission != CONTROLLER_PERMISSION || !s.launch.client.allows(permission) {
        if p.denied & permission == 0 {
            p.denied |= permission;
            if permission == CONTROLLER_PERMISSION {
                let (code, message) = denied_warning(event, &s.launch.client.name);
                s.launch.warnings.set(&code, message);
            } else {
                s.launch
                    .warnings
                    .set("background_game_input", CONTROLLER_ONLY);
            }
        }
        return None;
    }
    s.note_input(event, p.seen);
    if p.isolated.is_none() {
        p.isolated = Seat::of(h, s);
    }
    p.isolated.as_ref()?.port.input(&s.launch.id, event);
    reliable_direct_input_notice(event)
}

/// One pass of the control loop for this stream.
pub(super) fn poll(
    h: &Shared,
    host: &mut Host<ControlSocket>,
    peer_id: PeerID,
    p: &mut ControlPeer,
    s: &Arc<Session>,
) {
    if p.isolated.is_none() {
        p.isolated = Seat::of(h, s);
    }
    let Some(seat) = &p.isolated else { return };
    if !p.input_released && p.seen.elapsed() >= SILENCE {
        seat.port.quiet(&s.launch.id);
        p.input_released = true;
    }
    let Some((id, motors)) = seat.port.rumble(&s.launch.id) else {
        return;
    };
    let allowed = seat.rumble;
    let motors = [motors.low.to_le_bytes(), motors.high.to_le_bytes()].concat();
    for (kind, payload) in feedback_packets(id, RUMBLE_DATA, &motors) {
        if p.rumble.forward(allowed, kind, &payload)
            && let Ok(message) = p.encrypt(s, kind, &payload)
        {
            let _ = host.peer_mut(peer_id).send(
                FEEDBACK_CHANNEL,
                &Packet::new(message, PacketKind::Reliable),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workstation::games::{BackgroundGames, fake::Pad};
    use input::Input;

    /// A device that streams an isolated game, and the pad of that game.
    fn playing(fixture: &crate::state::test_support::Fixture) -> (Arc<Session>, ControlPeer, Pad) {
        let pad = Pad::plugged();
        let games: Arc<dyn BackgroundGames> = Arc::new(pad.clone());
        assert!(fixture.host.background_games.set(games).is_ok());
        let mut launch = fixture.launch(fixture.client(u32::MAX), Role::Stream);
        launch.isolated = true;
        let session = Session::new(launch.clone(), Default::default());
        let peer = ControlPeer::new(
            &fixture.host,
            &launch,
            PeerID(0),
            Some(session.clone()),
            &ControlSeqMemory::default(),
        );
        pad.bind(&launch.id);
        (session, peer, pad)
    }

    #[test]
    fn a_controller_reaches_the_games_pad_and_never_the_pc() {
        let fixture = crate::state::test_support::Fixture::new();
        let (session, mut peer, pad) = playing(&fixture);
        let press = Input::Controller {
            id: 0,
            active: 1,
            buttons: 0x1000,
            left_trigger: 0,
            right_trigger: 0,
            sticks: [0; 4],
        };
        assert!(deliver(&fixture.host, &mut peer, &session, &press).is_some());
        assert_eq!(pad.buttons(), 0x1000);
        for other in [
            Input::Relative { x: 5, y: 5 },
            Input::Text("x".into()),
            Input::Keyboard {
                key: 0x41,
                modifiers: 0,
                flags: 0,
                down: true,
            },
        ] {
            assert!(deliver(&fixture.host, &mut peer, &session, &other).is_none());
        }
        let warnings = session.launch.warnings.snapshot();
        assert!(warnings.iter().any(|w| w.code == "background_game_input"));
        // Not even a stray event in the PC's queue may make an injector.
        peer.inputs.push(Input::Relative { x: 5, y: 5 });
        let (wake, _keep) = wake_pair().unwrap();
        assert!(!super::super::input::ensure_input_ready(
            &fixture.host,
            &Arc::new(wake),
            &mut peer,
            &session,
        ));
        assert!(peer.injector.is_none() && peer.inputs.is_empty());
    }

    #[test]
    fn a_device_without_controller_permission_moves_nothing() {
        let fixture = crate::state::test_support::Fixture::new();
        let (session, mut peer, pad) = playing(&fixture);
        let mut launch = session.launch.clone();
        launch.client.perm = !CONTROLLER_PERMISSION;
        let session = Session::new(launch, Default::default());
        let press = Input::Controller {
            id: 0,
            active: 1,
            buttons: 0x1000,
            left_trigger: 0,
            right_trigger: 0,
            sticks: [0; 4],
        };
        assert!(deliver(&fixture.host, &mut peer, &session, &press).is_none());
        assert_eq!(pad.buttons(), 0);
    }

    #[test]
    fn nothing_that_reaches_the_pc_gets_through() {
        let fixture = crate::state::test_support::Fixture::new();
        let session = fixture.session(fixture.client(u32::MAX), Role::Stream);
        // Clipboard, cursor, text focus, keyboard layout, quick suspend,
        // party audio, phase lock, server commands, link notices.
        for kind in [
            0x3001u16, 0x3002, 0x5508, 0x5538, 0x553b, 0x553e, 0x5548, 0x554b, 0x554c, 0x5601,
            0x5602, 0x5505,
        ] {
            assert!(!admits(&session, kind), "{kind:#x}");
        }
        for kind in [0x0109, 0x0200, 0x0206, 0x0302] {
            assert!(admits(&session, kind), "{kind:#x}");
        }
    }

    #[test]
    fn the_session_thread_hands_over_before_it_touches_the_pc() {
        let fixture = crate::state::test_support::Fixture::new();
        let (session, _peer, pad) = playing(&fixture);
        let media = Media::loopback().unwrap();
        let run = |session: &Arc<Session>| {
            media
                .spawn_session(&fixture.host, session)
                .unwrap()
                .join()
                .unwrap();
        };
        run(&session);
        assert_eq!(pad.streamed(), std::slice::from_ref(&session.launch.id));
        assert!(session.stopping() && !session.failed());
        // Without a provider the stream fails. It never falls back to the PC.
        fixture.host.background_games.take();
        let session = Session::new(session.launch.clone(), Default::default());
        run(&session);
        assert!(session.failed());
        assert_eq!(pad.streamed().len(), 1);
        assert!(!session.monitor_switch_eligible.load(Ordering::Acquire));
        assert_eq!(session.stats.frames.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_reported_loss_asks_the_game_for_a_keyframe() {
        let fixture = crate::state::test_support::Fixture::new();
        let session = fixture.session(fixture.client(u32::MAX), Role::Stream);
        session.idr.store(false, Ordering::Release);
        assert!(!admits(&session, 0x0301));
        assert!(session.idr.load(Ordering::Acquire));
        assert!(!session.invalidation_pending.load(Ordering::Acquire));
    }
}
