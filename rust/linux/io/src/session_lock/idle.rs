//! Whether nobody uses the PC, as KDE Plasma, Sway and Hyprland tell it on Wayland. Mutter and the
//! desktops on X11 answer on the session bus instead.
use anyhow::{Context, Result};
use rubylight_linux_desktop::{
    wayland_client::{
        Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{
            wl_registry::{self, WlRegistry},
            wl_seat::WlSeat,
        },
    },
    wayland_protocols::ext::idle_notify::v1::client::{
        ext_idle_notification_v1::{Event, ExtIdleNotificationV1},
        ext_idle_notifier_v1::ExtIdleNotifierV1,
    },
};
use std::time::Duration;

struct State {
    idle: bool,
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
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ExtIdleNotifierV1);

/// The compositor's word that the last input is at least so long ago. The two small events of a
/// break wait in the socket until somebody asks.
pub(super) struct Idle {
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
        let mut state = State { idle: false };
        queue.roundtrip(&mut state)?;
        Ok(Self { queue, state })
    }

    pub(super) fn now(&mut self) -> Result<bool> {
        self.queue.roundtrip(&mut self.state)?;
        Ok(self.state.idle)
    }
}
