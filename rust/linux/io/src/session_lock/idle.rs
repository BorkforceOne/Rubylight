//! Whether nobody uses the PC, as KDE Plasma, Sway and Hyprland tell it on Wayland. Mutter and the
//! desktops on X11 answer on the session bus instead.
use anyhow::{Context, Result};
use async_io::{Async, Timer};
use futures_lite::future;
use rubylight_linux_desktop::{
    wayland_client::{
        Connection, Dispatch, EventQueue, Proxy, QueueHandle,
        backend::WaylandError,
        delegate_noop,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{
            wl_callback::{self, WlCallback},
            wl_registry::{self, WlRegistry},
            wl_seat::WlSeat,
        },
    },
    wayland_protocols::ext::idle_notify::v1::client::{
        ext_idle_notification_v1::{Event, ExtIdleNotificationV1},
        ext_idle_notifier_v1::ExtIdleNotifierV1,
    },
};
use std::{
    io::ErrorKind,
    os::fd::{AsFd, OwnedFd},
    time::Duration,
};

/// How long the compositor may take to answer; one that hangs must not hold up the host.
const ANSWER: Duration = Duration::from_secs(1);

struct State {
    idle: bool,
    answered: bool,
}
impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<ExtIdleNotificationV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtIdleNotificationV1,
        event: Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.idle = matches!(event, Event::Idled);
    }
}
impl Dispatch<WlCallback, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.answered = true;
    }
}
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ExtIdleNotifierV1);

/// The compositor's word that the last input is at least so long ago.
pub(super) struct Idle {
    connection: Connection,
    socket: Async<OwnedFd>,
    queue: EventQueue<State>,
    state: State,
}
impl Idle {
    pub(super) fn watch(after: Duration) -> Result<Self> {
        let connection = rubylight_linux_desktop::connect()?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let handle = queue.handle();
        let seat: WlSeat = globals.bind(&handle, 1..=1, ()).context("no seat")?;
        let notifier: ExtIdleNotifierV1 = globals
            .bind(&handle, 1..=2, ())
            .context("the compositor does not tell when nobody uses the PC")?;
        let after = after.as_millis() as u32;
        // An app that keeps the display on does not stand for a person.
        if notifier.version() >= 2 {
            notifier.get_input_idle_notification(after, &seat, &handle, ());
        } else {
            notifier.get_idle_notification(after, &seat, &handle, ());
        }
        let mut state = State {
            idle: false,
            answered: false,
        };
        queue.roundtrip(&mut state)?;
        Ok(Self {
            socket: Async::new_nonblocking(connection.as_fd().try_clone_to_owned()?)?,
            connection,
            queue,
            state,
        })
    }

    async fn read(&mut self) -> Result<()> {
        self.socket.readable().await?;
        if let Some(events) = self.queue.prepare_read() {
            match events.read() {
                Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => {}
                read => _ = read?,
            }
        }
        self.queue.dispatch_pending(&mut self.state)?;
        Ok(())
    }

    /// Reads what the compositor says until the connection ends. It drops a client that lets the
    /// two events of every break pile up.
    pub(super) async fn follow(&mut self) {
        while self.read().await.is_ok() {}
    }

    /// An error means that the connection ended.
    pub(super) fn now(&mut self) -> Result<bool> {
        self.state.answered = false;
        self.connection.display().sync(&self.queue.handle(), ());
        self.queue.flush()?;
        future::block_on(future::or(
            async {
                while !self.state.answered {
                    self.read().await?;
                }
                Ok(self.state.idle)
            },
            async {
                Timer::after(ANSWER).await;
                Ok(false)
            },
        ))
    }
}
