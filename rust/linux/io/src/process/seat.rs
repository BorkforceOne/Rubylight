//! Bind kernel input to this graphical login. Session changes reach the
//! control workers through one atomic load, never a bus call per input event.
use super::session::{SAVER, SAVER_PATH, login_path, login_session_on, uid};
use anyhow::{Context, Result, bail, ensure};
use futures_lite::{StreamExt, future};
use std::{
    collections::HashMap,
    sync::atomic::{AtomicU8, Ordering},
    thread::JoinHandle,
};
use zbus::{
    MatchRule, Message, MessageStream,
    blocking::{Connection, Proxy, fdo::DBusProxy},
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue},
};

const LOGIN: &str = "org.freedesktop.login1";
const ROOT: &str = "/org/freedesktop/login1";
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

/// A private subscription bound to one service owner and one session object.
/// The seat and Work lock watches need the same ordering and lifetime checks.
pub(crate) struct SessionSignals {
    pub(super) proxy: Proxy<'static>,
    service: &'static str,
    messages: MessageStream,
}

pub(crate) enum SessionChange {
    Value(bool),
    Invalidated,
}

impl SessionSignals {
    pub(crate) fn pin_login(timeout: std::time::Duration) -> Result<Self> {
        let bus = zbus::blocking::connection::Builder::system()?
            .method_timeout(timeout)
            .build()?;
        Self::subscribe(&bus, LOGIN, ROOT, login_session_on)
    }

    pub(crate) fn login() -> Result<Self> {
        let watch = Self::pin_login(std::time::Duration::from_secs(2))?;
        let (user, _): (u32, OwnedObjectPath) = watch.proxy.get_property("User")?;
        ensure!(
            user == uid()
                && matches!(
                    watch.proxy.get_property::<String>("Type")?.as_str(),
                    "wayland" | "x11"
                ),
            "no graphical session belonging to this user"
        );
        Ok(watch)
    }

    pub(crate) fn saver(bus: &Connection) -> Result<(Self, bool)> {
        let mut watch = Self::subscribe(bus, SAVER, SAVER_PATH, |bus, owner| {
            Ok(Proxy::new(bus, owner.to_owned(), SAVER_PATH, SAVER)?)
        })?;
        let reply = watch.proxy.call_method("GetActive", &())?;
        future::block_on(watch.through(&reply))?;
        Ok((watch, reply.body().deserialize()?))
    }

    fn subscribe(
        bus: &Connection,
        service: &'static str,
        path: &str,
        connect: impl FnOnce(&Connection, &str) -> Result<Proxy<'static>>,
    ) -> Result<Self> {
        let dbus = DBusProxy::new(bus)?;
        // Start listening before resolving the well-known name. A replacement
        // must never supply a reply or signal for the session we pinned.
        let messages = MessageStream::from(bus.inner());
        dbus.add_match_rule(
            MatchRule::builder()
                .msg_type(Type::Signal)
                .sender("org.freedesktop.DBus")?
                .interface("org.freedesktop.DBus")?
                .member("NameOwnerChanged")?
                .arg(0, service)?
                .build(),
        )?;
        let owner = dbus.get_name_owner(service.try_into()?)?;
        dbus.add_match_rule(
            MatchRule::builder()
                .msg_type(Type::Signal)
                .sender(owner.as_str())?
                .path_namespace(path)?
                .build(),
        )?;
        Ok(Self {
            proxy: connect(bus, owner.as_str())?,
            service,
            messages,
        })
    }

    /// The unfiltered stream contains the method reply too. Discard state
    /// changes superseded by this snapshot, but never skip loss of the
    /// pinned owner or session while the read was in flight.
    async fn through(&mut self, reply: &Message) -> Result<()> {
        while self.message().await?.recv_position() < reply.recv_position() {}
        Ok(())
    }

    /// The proxy cache may lag behind a signal on this subscription. A fresh
    /// reply supersedes any queued older changes on the same connection.
    pub(crate) async fn read(&mut self, key: &str) -> Result<bool> {
        let reply = self
            .proxy
            .connection()
            .inner()
            .call_method(
                Some(self.proxy.destination().as_str()),
                self.proxy.path().as_str(),
                Some(PROPERTIES),
                "Get",
                &(self.proxy.interface().as_str(), key),
            )
            .await?;
        let value = reply.body().deserialize::<OwnedValue>()?;
        self.through(&reply).await?;
        Ok(bool::try_from(value)?)
    }

    async fn message(&mut self) -> Result<Message> {
        let message = self.messages.next().await.context("the bus closed")??;
        if message.message_type() != Type::Signal {
            return Ok(message);
        }
        let header = message.header();
        let owner = self.proxy.destination().as_str();
        let sender = header.sender().map(|name| name.as_str());
        let member = header.member().map(|name| name.as_str());
        if sender == Some("org.freedesktop.DBus")
            && member == Some("NameOwnerChanged")
            && message
                .body()
                .deserialize::<(&str, &str, &str)>()
                .is_ok_and(|(name, old, _)| name == self.service && old == owner)
        {
            bail!("{} changed owner", self.service);
        }
        if self.service == LOGIN
            && sender == Some(owner)
            && header.path().is_some_and(|path| path.as_str() == ROOT)
            && header
                .interface()
                .is_some_and(|i| i.as_str() == "org.freedesktop.login1.Manager")
            && member == Some("SessionRemoved")
            && message
                .body()
                .deserialize::<(String, OwnedObjectPath)>()
                .is_ok_and(|(_, path)| *path == *self.proxy.path())
        {
            bail!("the graphical login ended");
        }
        Ok(message)
    }

    /// Re-resolve "auto" on a full check. A new login must not inherit an
    /// earlier subscription even when it belongs to the same user.
    pub(crate) fn login_properties(&mut self) -> Result<Message> {
        let bus = self.proxy.connection();
        let owner = self.proxy.destination().as_str();
        ensure!(
            *login_path(bus, owner)? == *self.proxy.path(),
            "the graphical login changed"
        );
        let reply = bus.call_method(
            Some(owner),
            self.proxy.path().as_str(),
            Some(PROPERTIES),
            "GetAll",
            &(self.proxy.interface().as_str(),),
        )?;
        future::block_on(self.through(&reply))?;
        Ok(reply)
    }

    // Unicast signals can bypass the bus's match rules.
    fn is_session_signal(&self, message: &Message) -> bool {
        let header = message.header();
        message.message_type() == Type::Signal
            && header
                .sender()
                .is_some_and(|name| name.as_str() == self.proxy.destination().as_str())
            && header.path() == Some(self.proxy.path())
    }

    /// Drain already delivered notices without waiting for another bus round
    /// trip. A busy queue also requires a fresh snapshot before proceeding.
    pub(crate) fn unchanged(&mut self) -> Result<bool> {
        ensure!(
            !self.proxy.connection().inner().is_closed(),
            "the system bus closed"
        );
        for _ in 0..64 {
            let Some(message) = future::block_on(future::poll_once(self.message())) else {
                return Ok(true);
            };
            if self.is_session_signal(&message?) {
                return Ok(false);
            }
        }
        Ok(false)
    }

    pub(crate) async fn next(&mut self, key: &str) -> Result<SessionChange> {
        loop {
            let message = self.message().await?;
            if !self.is_session_signal(&message) {
                continue;
            }
            let header = message.header();
            let member = header.member().map(|name| name.as_str());
            if self.service == SAVER {
                if header.interface() == Some(self.proxy.interface())
                    && member == Some("ActiveChanged")
                {
                    return Ok(SessionChange::Value(message.body().deserialize()?));
                }
                continue;
            }
            // Lock and Unlock are requests to a locker. Only its report
            // through LockedHint confirms an actual state change.
            if header.interface().is_none_or(|i| i.as_str() != PROPERTIES)
                || member != Some("PropertiesChanged")
            {
                continue;
            }
            type Changes = (String, HashMap<String, OwnedValue>, Vec<String>);
            let (target, mut changed, invalid) = message.body().deserialize::<Changes>()?;
            if target == self.proxy.interface().as_str() {
                if let Some(value) = changed.remove(key) {
                    return Ok(SessionChange::Value(bool::try_from(value)?));
                }
                if invalid.iter().any(|name| name == key) {
                    return Ok(SessionChange::Invalidated);
                }
            }
        }
    }
}

/// A private Wayland compositor can run without logind, for example in a
/// container. In that case it can use only its own compositor input protocols.
pub struct SeatWatch(Option<(Connection, JoinHandle<()>)>);

impl SeatWatch {
    pub fn start(on_leave: impl Fn() + Send + 'static) -> Result<Self> {
        let mut signals = SessionSignals::login()?;
        let bus = signals.proxy.connection().clone();
        let (seat, _): (String, OwnedObjectPath) = signals.proxy.get_property("Seat")?;
        let here = if seat == "seat0" {
            PRIMARY
        } else {
            COMPOSITOR_ONLY
        };
        let active = future::block_on(signals.read("Active"))?;
        if super::boot::needs_seat() {
            ensure!(
                here == PRIMARY && active && !signals.proxy.get_property::<bool>("Remote")?,
                "no active local graphical session"
            );
        }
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
                observe(signals, &update);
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

fn observe(mut signals: SessionSignals, update: impl Fn(bool)) {
    while let Ok(change) = future::block_on(signals.next("Active")) {
        match change {
            SessionChange::Value(false) => {
                update(false);
                continue;
            }
            // Withdraw permission before a potentially slow read.
            SessionChange::Invalidated => update(false),
            SessionChange::Value(true) => (),
        }
        if console_moved_on() {
            // A failed read can mean we observed the end of the session
            // while waiting for the reply. Never accept a later reactivation.
            let Ok(active) = future::block_on(signals.read("Active")) else {
                break;
            };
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
