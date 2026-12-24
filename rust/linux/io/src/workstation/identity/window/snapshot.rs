//! One checked connection per application scan. Keep it across frames to
//! distinguish a live resource from a new window reusing the very same XID.
use super::{WorkerIdentity, x11_owner};
use anyhow::{Context, Result, ensure};
use std::{collections::BTreeSet, sync::Mutex};
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        xproto::{
            AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, MapState,
            WindowClass,
        },
    },
    rust_connection::RustConnection,
};

const LIMIT: usize = 4096;

#[derive(PartialEq)]
pub(super) struct Client {
    pub id: u32,
    frame: u32,
    pub origin: (i32, i32),
    pub size: (u32, u32),
    pub transient: Option<u32>,
}

pub(super) struct Snapshot {
    pub connection: RustConnection,
    root: u32,
    manager: Option<u32>,
    changes: Mutex<Changes>,
}

#[derive(Default)]
struct Changes {
    ended: BTreeSet<u32>,
    generation: u64,
}

impl Snapshot {
    pub fn new(worker: &WorkerIdentity) -> Result<Self> {
        let (connection, root) = worker.display().connect()?;
        connection
            .change_window_attributes(
                root,
                &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY),
            )?
            .check()?;
        Ok(Self {
            connection,
            root,
            manager: worker.window_manager(),
            changes: Mutex::default(),
        })
    }

    /// The private server is either bare or managed by our pinned Openbox.
    /// Its frame is the only permitted intermediate parent.
    pub fn clients(&self, pid: u32) -> Result<Vec<u32>> {
        let c = &self.connection;
        let roots = c.query_tree(self.root)?.reply()?.children;
        let mut count = roots.len();
        ensure!(count <= LIMIT);
        let mut windows = Vec::new();
        for top in roots {
            let owner = x11_owner(c, top)?;
            if owner == pid && self.visible(top)? {
                windows.push(top);
            } else if Some(owner) == self.manager {
                let frame = c.query_tree(top)?.reply()?;
                count += frame.children.len();
                ensure!(count <= LIMIT && frame.parent == self.root);
                for child in frame.children {
                    if x11_owner(c, child)? == pid && self.visible(child)? {
                        windows.push(child);
                    }
                }
            }
        }
        Ok(windows)
    }

    fn visible(&self, id: u32) -> Result<bool> {
        let attributes = self.connection.get_window_attributes(id)?.reply()?;
        Ok(attributes.class == WindowClass::INPUT_OUTPUT
            && attributes.map_state == MapState::VIEWABLE
            && !attributes.override_redirect)
    }

    pub fn focus(&self) -> Result<(u32, u32)> {
        let c = &self.connection;
        let mut id = c.get_input_focus()?.reply()?.focus;
        ensure!(id > 1 && id != self.root);
        let owner = x11_owner(c, id)?;
        ensure!(Some(owner) != self.manager);
        for _ in 0..32 {
            let parent = c.query_tree(id)?.reply()?.parent;
            if parent == self.root {
                return Ok((id, owner));
            }
            let pid = x11_owner(c, parent)?;
            if Some(pid) == self.manager {
                ensure!(c.query_tree(parent)?.reply()?.parent == self.root);
                return Ok((id, owner));
            }
            ensure!(pid == owner, "keyboard focus crosses processes");
            id = parent;
        }
        anyhow::bail!("window hierarchy too deep")
    }

    pub fn transient(&self, id: u32) -> Result<Option<u32>> {
        let reply = self
            .connection
            .get_property(
                false,
                id,
                AtomEnum::WM_TRANSIENT_FOR,
                AtomEnum::WINDOW,
                0,
                1,
            )?
            .reply()?;
        if reply.type_ == 0 {
            return Ok(None);
        }
        ensure!(
            reply.bytes_after == 0
                && reply.value_len == 1
                && reply.type_ == u32::from(AtomEnum::WINDOW)
        );
        let parent = reply
            .value32()
            .and_then(|mut ids| ids.next())
            .context("malformed window owner")?;
        ensure!(parent != 0 && parent != id);
        Ok(Some(parent))
    }

    pub fn pin(&self, id: u32, pid: u32) -> Result<Client> {
        let c = &self.connection;
        let watch = ChangeWindowAttributesAux::new()
            .event_mask(EventMask::STRUCTURE_NOTIFY | EventMask::PROPERTY_CHANGE);
        c.change_window_attributes(id, &watch)?.check()?;
        ensure!(x11_owner(c, id)? == pid);
        let parent = c.query_tree(id)?.reply()?.parent;
        if parent != self.root {
            // Hiding the frame without unmapping its child must end the
            // binding, even if the frame is shown again between two reads.
            c.change_window_attributes(parent, &watch)?.check()?;
            ensure!(
                Some(x11_owner(c, parent)?) == self.manager
                    && c.query_tree(parent)?.reply()?.parent == self.root
            );
        }
        let transient = self.transient(id)?;
        if let Some(owner) = transient {
            ensure!(x11_owner(c, owner)? == pid);
        }
        let client = self.geometry(id, parent, transient)?;
        self.drain(&client)?;
        Ok(client)
    }

    fn geometry(&self, id: u32, frame: u32, transient: Option<u32>) -> Result<Client> {
        let geometry = self.connection.get_geometry(id)?;
        let origin = self.connection.translate_coordinates(id, self.root, 0, 0)?;
        ensure!(self.visible(id)?, "application window hidden");
        let geometry = geometry.reply()?;
        let origin = origin.reply()?;
        ensure!(
            geometry.root == self.root
                && origin.same_screen
                && geometry.width > 0
                && geometry.height > 0
        );
        Ok(Client {
            id,
            frame,
            origin: (i32::from(origin.dst_x), i32::from(origin.dst_y)),
            size: (u32::from(geometry.width), u32::from(geometry.height)),
            transient,
        })
    }

    pub fn check(&self, client: &Client) -> Result<u64> {
        ensure!(
            self.geometry(client.id, client.frame, client.transient)? == *client,
            "workstation window changed"
        );
        self.drain(client)
    }

    fn drain(&self, client: &Client) -> Result<u64> {
        let mut changes = self
            .changes
            .lock()
            .map_err(|_| anyhow::anyhow!("window watcher stopped"))?;
        for _ in 0..LIMIT {
            let Some(event) = self.connection.poll_for_event()? else {
                ensure!(
                    !changes.ended.contains(&client.id) && !changes.ended.contains(&client.frame),
                    "workstation window ended"
                );
                return Ok(changes.generation + 1);
            };
            let ended = match event {
                // Root notifications update the dialog list only. Remember
                // identities just for the windows and frames we watch.
                Event::DestroyNotify(e) => (e.event == e.window).then_some(e.window),
                Event::ReparentNotify(e) => (e.event == e.window).then_some(e.window),
                Event::UnmapNotify(e) => (e.event == e.window).then_some(e.window),
                Event::PropertyNotify(e) if e.atom == u32::from(AtomEnum::WM_TRANSIENT_FOR) => {
                    Some(e.window)
                }
                Event::MapNotify(_) => None,
                Event::Error(_) => anyhow::bail!("X server refused a window query"),
                _ => continue,
            };
            changes.generation += 1;
            if let Some(window) = ended {
                changes.ended.insert(window);
                ensure!(changes.ended.len() <= LIMIT);
            }
        }
        anyhow::bail!("workstation windows changing too quickly")
    }
}
