//! Numbered input (`rubylight_protocol::input_repeat`): a client that asked for it repeats what
//! this host has not confirmed in every direct datagram, so a lost packet costs nothing.

use super::super::*;
use super::input::handle_input_packet;
use super::peer::ControlPeer;
use super::socket::ControlSocket;
use rubylight_protocol::input_repeat::{
    Confirm, INPUT_REPEAT_MESSAGE_TYPE, Receiver, encode_confirmed,
};

/// One control connection's numbered input.
pub(super) struct PeerRepeat {
    receiver: Receiver,
    /// The confirmation the client waits for.
    confirm: Confirm,
}

impl PeerRepeat {
    /// For a stream whose launch asked, and so whose DESCRIBE listed the message.
    pub(super) fn offered(s: &Session) -> Option<Box<Self>> {
        crate::extensions::input_repeat_stream(&s.launch).then(|| {
            Box::new(Self {
                receiver: Receiver::default(),
                confirm: Confirm::No,
            })
        })
    }

    /// The host let go of everything: a state the client still repeats is applied again.
    pub(super) fn released(&mut self) {
        self.receiver.released();
    }
}

/// Applies a direct datagram: transitions this host lacks, in order, then the newest states.
pub(super) fn take_datagram(
    h: &Shared,
    peer_channels: usize,
    p: &mut ControlPeer,
    s: &Arc<Session>,
    seq: u32,
    body: &[u8],
) {
    let Some(mut repeat) = p.repeat.take() else {
        return;
    };
    let applied = repeat.receiver.datagram(seq, body, |packet| {
        handle_input_packet(h, peer_channels, p, s, packet, true, &mut Vec::new());
    });
    match applied {
        Ok(confirm) => repeat.confirm = repeat.confirm.max(confirm),
        Err(error) => tracing::debug!(?error, "invalid direct input datagram"),
    }
    p.repeat = Some(repeat);
}

/// Applies a transition ENet delivered (`0x5554`), unless a datagram was faster.
pub(super) fn take_message(
    h: &Shared,
    peer_channels: usize,
    p: &mut ControlPeer,
    s: &Arc<Session>,
    payload: &[u8],
) {
    let Some(mut repeat) = p.repeat.take() else {
        return;
    };
    let applied = repeat.receiver.message(payload, |packet| {
        handle_input_packet(h, peer_channels, p, s, packet, true, &mut Vec::new());
    });
    if let Err(error) = applied {
        tracing::debug!(?error, "invalid numbered input");
    }
    p.repeat = Some(repeat);
}

/// Tells each client which datagram its host has applied: at once after new transitions, and
/// with `tick` (every few milliseconds) also after states.
pub(super) fn send_confirmations(
    host: &mut Host<ControlSocket>,
    peers: &mut HashMap<PeerID, ControlPeer>,
    tick: bool,
) {
    let mut sent = false;
    for (peer_id, p) in peers.iter_mut() {
        let Some(repeat) = &mut p.repeat else {
            continue;
        };
        if repeat.confirm == Confirm::No || repeat.confirm == Confirm::Soon && !tick {
            continue;
        }
        repeat.confirm = Confirm::No;
        let payload = encode_confirmed(repeat.receiver.confirmed());
        let Some(s) = p.session.clone().filter(|s| !s.stopping()) else {
            continue;
        };
        // Lost ones don't matter: the client's next repeat asks again.
        if let Ok(message) = p.encrypt(&s, INPUT_REPEAT_MESSAGE_TYPE, &payload) {
            let kind = PacketKind::AlwaysUnreliable { sequenced: false };
            sent |= host
                .peer_mut(*peer_id)
                .send(0, &Packet::new(message, kind))
                .is_ok();
        }
    }
    if sent {
        host.flush();
    }
}
