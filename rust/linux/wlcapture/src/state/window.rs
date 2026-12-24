//! Resolve a compositor's foreign-toplevel identifier on the capture connection. Matching
//! titles or application IDs would allow another window to replace the one the user picked.
use super::{Error, ExtImageCaptureSourceV1, State};
use wayland_client::{Connection, Dispatch, QueueHandle, delegate_noop, event_created_child};
use wayland_protocols::ext::{
    foreign_toplevel_list::v1::client::{
        ext_foreign_toplevel_handle_v1::{self as handle, ExtForeignToplevelHandleV1 as Handle},
        ext_foreign_toplevel_list_v1::{self as list, ExtForeignToplevelListV1 as List},
    },
    image_capture_source::v1::client::ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1 as Manager,
};

#[derive(Default)]
pub(super) struct Target {
    id: String,
    pub manager: Option<Manager>,
    handle: Option<Handle>,
}

impl Target {
    pub fn new(id: &str) -> Self {
        Self {
            id: id.into(),
            ..Self::default()
        }
    }
    pub fn source(&self, queue: &QueueHandle<State>) -> Result<ExtImageCaptureSourceV1, Error> {
        let manager = self.manager.as_ref().ok_or(Error::Unsupported)?;
        let window = self.handle.as_ref().ok_or(Error::OutputGone)?;
        Ok(manager.create_source(window, queue, ()))
    }
}

impl Dispatch<List, ()> for State {
    fn event(
        _: &mut Self,
        list: &List,
        event: list::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let list::Event::Finished = event {
            list.destroy();
        }
    }
    event_created_child!(State, List, [
        list::EVT_TOPLEVEL_OPCODE => (Handle, ()),
    ]);
}

impl Dispatch<Handle, ()> for State {
    fn event(
        state: &mut Self,
        window: &Handle,
        event: handle::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(target) = &mut state.window else {
            return;
        };
        match event {
            handle::Event::Identifier { identifier } if identifier == target.id => {
                target.handle = Some(window.clone());
            }
            handle::Event::Identifier { .. } => window.destroy(),
            handle::Event::Closed if Some(window) == target.handle.as_ref() => {
                state.trouble = Some(Error::OutputGone);
                target.handle = None;
                window.destroy();
            }
            _ => {}
        }
    }
}
delegate_noop!(State: Manager);

pub(super) fn find(
    registry: &wayland_client::protocol::wl_registry::WlRegistry,
    name: u32,
    queue: &QueueHandle<State>,
) {
    // Binding sends the complete initial list. No later window can be the requested one.
    registry.bind::<List, _, _>(name, 1, queue, ()).stop();
}
