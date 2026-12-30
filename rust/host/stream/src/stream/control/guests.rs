//! A negotiated peer gets a reliable nudge when the guest list or join policy changes.
//! The client reads once at start. The peer records the revision before that read, so
//! even a change during the read schedules another one. Reconnects start afresh.

use super::super::*;
use super::peer::ControlPeer;
use super::socket::ControlSocket;
use rubylight_protocol::guests_changed::{GUESTS_CHANGED_MESSAGE_TYPE, NOTICE};

pub(super) fn revision(h: &Shared) -> ((u64, u64), u64) {
    (
        h.device_guests.revision(),
        h.config_version.load(Ordering::Acquire),
    )
}

pub(super) fn send(
    h: &Shared,
    host: &mut Host<ControlSocket>,
    peer_id: PeerID,
    p: &mut ControlPeer,
    s: &Arc<Session>,
) {
    let Some(last) = p.guest_revision else { return };
    let current = revision(h);
    if last == current {
        return;
    }
    // A failed send leaves the revision due on the next pass.
    if let Ok(message) = p.encrypt(s, GUESTS_CHANGED_MESSAGE_TYPE, &NOTICE)
        && host
            .peer_mut(peer_id)
            .send(0, &Packet::new(message, PacketKind::Reliable))
            .is_ok()
    {
        p.guest_revision = Some(current);
    }
}
