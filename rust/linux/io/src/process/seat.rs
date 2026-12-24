//! Bind kernel input to this graphical login. Session changes reach the
//! control workers through one atomic load, never a bus call per input event.
use super::session::{login_session_on, uid};
use anyhow::{Result, ensure};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU8, Ordering},
    thread::JoinHandle,
};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator, Proxy, fdo::DBusProxy},
    message::{Sequence, Type},
    zvariant::{OwnedObjectPath, OwnedValue},
};

const LOGIN: &str = "org.freedesktop.login1";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const COMPOSITOR_ONLY: u8 = 0;
const PRIMARY: u8 = 1;
const AWAY: u8 = 2;
const ENDED: u8 = 3;
static SEAT: AtomicU8 = AtomicU8::new(COMPOSITOR_ONLY);

pub(crate) fn end_seat() {
    SEAT.store(ENDED, Ordering::Release);
}

pub fn console_moved_on() -> bool {
    matches!(SEAT.load(Ordering::Acquire), AWAY | ENDED)
}
pub fn is_console_session_for_virtual_hid_quiet() -> bool {
    SEAT.load(Ordering::Acquire) == PRIMARY
}

pub(crate) fn require_kernel_input() -> std::io::Result<()> {
    if is_console_session_for_virtual_hid_quiet() {
        Ok(())
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "virtual hardware requires the active graphical login on seat0",
        ))
    }
}

/// Bypass the proxy cache. Its invalidation runs on a different task and can
/// lag behind the seat watcher. The reply supersedes any queued older changes.
fn read_active(session: &Proxy<'_>) -> Result<(bool, Sequence)> {
    let reply = session.connection().call_method(
        Some(session.destination().as_str()),
        session.path().as_str(),
        Some(PROPERTIES),
        "Get",
        &(session.interface().as_str(), "Active"),
    )?;
    let value = reply.body().deserialize::<OwnedValue>()?;
    Ok((bool::try_from(value)?, reply.recv_position()))
}

/// A private Wayland compositor can run without logind, for example in a
/// container. In that case it can use only its own compositor input protocols.
pub struct SeatWatch(Option<(Connection, JoinHandle<()>)>);

impl SeatWatch {
    pub fn start(on_leave: impl Fn() + Send + 'static) -> Result<Self> {
        let bus = zbus::blocking::connection::Builder::system()?
            .method_timeout(std::time::Duration::from_secs(2))
            .build()?;
        let dbus = DBusProxy::new(&bus)?;
        // Watch owner changes before looking up login1. Pin both the method
        // calls and signal source to that owner, even across a daemon restart.
        let messages = MessageIterator::from(&bus);
        dbus.add_match_rule(
            MatchRule::builder()
                .msg_type(Type::Signal)
                .sender("org.freedesktop.DBus")?
                .interface("org.freedesktop.DBus")?
                .member("NameOwnerChanged")?
                .arg(0, LOGIN)?
                .build(),
        )?;
        let owner = dbus.get_name_owner(LOGIN.try_into()?)?;
        dbus.add_match_rule(
            MatchRule::builder()
                .msg_type(Type::Signal)
                .sender(owner.as_str())?
                .path_namespace("/org/freedesktop/login1")?
                .build(),
        )?;
        let session = login_session_on(&bus, owner.as_str())?;
        let (user, _): (u32, OwnedObjectPath) = session.get_property("User")?;
        let (seat, _): (String, OwnedObjectPath) = session.get_property("Seat")?;
        ensure!(
            user == uid()
                && matches!(
                    session.get_property::<String>("Type")?.as_str(),
                    "wayland" | "x11"
                ),
            "no graphical session belonging to this user"
        );
        let here = if seat == "seat0" {
            PRIMARY
        } else {
            COMPOSITOR_ONLY
        };
        let (active, position) = read_active(&session)?;
        ensure!(
            dbus.get_name_owner(LOGIN.try_into()?)? == owner,
            "the login manager changed during startup"
        );
        let update = move |active| {
            let state = if active { here } else { AWAY };
            let previous = SEAT.fetch_update(Ordering::AcqRel, Ordering::Acquire, |current| {
                (current != ENDED).then_some(state)
            });
            if !active && previous.is_ok_and(|was| was != AWAY) {
                on_leave();
            }
        };
        update(active);
        let spawn = std::thread::Builder::new()
            .name("login-seat".into())
            .spawn(move || {
                observe(messages, session, position, &update);
                // Never follow a different session after logout or a bus restart.
                update(false);
            });
        match spawn {
            Ok(worker) => Ok(Self(Some((bus, worker)))),
            Err(error) => {
                SEAT.store(AWAY, Ordering::Release);
                Err(error.into())
            }
        }
    }
}

fn observe(
    messages: MessageIterator,
    session: Proxy<'_>,
    mut position: Sequence,
    update: impl Fn(bool),
) {
    let owner = session.destination().as_str();
    for message in messages {
        let Ok(message) = message else { break };
        let header = message.header();
        if header.message_type() != Type::Signal {
            continue;
        }
        let sender = header.sender().map(|name| name.as_str());
        let member = header.member().map(|name| name.as_str());
        let interface = header.interface().map(|name| name.as_str());
        if sender == Some("org.freedesktop.DBus")
            && member == Some("NameOwnerChanged")
            && message
                .body()
                .deserialize::<(&str, &str, &str)>()
                .is_ok_and(|(name, old, _)| name == LOGIN && old == owner)
        {
            break;
        }
        // Unicast signals can bypass the bus's match rules.
        if sender != Some(owner) {
            continue;
        }
        if interface == Some("org.freedesktop.login1.Manager")
            && member == Some("SessionRemoved")
            && message
                .body()
                .deserialize::<(String, OwnedObjectPath)>()
                .is_ok_and(|(_, path)| *path == *session.path())
        {
            break;
        }
        if message.recv_position() <= position
            || header.path() != Some(session.path())
            || interface != Some(PROPERTIES)
            || member != Some("PropertiesChanged")
        {
            continue;
        }
        type Change = (String, HashMap<String, OwnedValue>, Vec<String>);
        let Ok((target, mut changed, invalid)) = message.body().deserialize::<Change>() else {
            break;
        };
        if target != session.interface().as_str() {
            continue;
        }
        if let Some(value) = changed.remove("Active") {
            if !bool::try_from(value).unwrap_or(false) {
                update(false);
                continue;
            }
        } else if invalid.iter().any(|key| key == "Active") {
            // Withdraw permission before a potentially slow read.
            update(false);
        } else {
            continue;
        }
        if console_moved_on()
            && let Ok((active, at)) = read_active(&session)
        {
            position = at;
            update(active);
        }
    }
}

impl Drop for SeatWatch {
    fn drop(&mut self) {
        if let Some((bus, worker)) = self.0.take() {
            let _ = bus.close();
            // The watcher revokes access before another watch can start.
            let _ = worker.join();
        }
    }
}
