//! Clipboard of one private Work desktop. The worker keeps a pinned XFixes
//! subscription for its entire lifetime, including while no device is attached.
//! No connection, selection or bytes are shared with the host's login.
use super::{
    identity::WorkerIdentity,
    supervisor::service::bulk::{self, Bytes, Kind, Payload, wipe},
};
use anyhow::{Context, Result, ensure};
use butterpollo_session::{
    clipboard_image,
    workstation::{provider::clipboard::Item, supervisor::rpc::fenced},
};
use std::sync::Arc;
use x11rb::{
    connection::Connection,
    protocol::xproto::{ConnectionExt as _, CreateWindowAux, EventMask, WindowClass},
    rust_connection::RustConnection,
};

mod owner;
mod read;
use owner::{Change, Offer, Owner};

x11rb::atom_manager! {
    Atoms: Cookies {
        CLIPBOARD, CLIPBOARD_MANAGER, TARGETS, UTF8_STRING, INCR,
        TEXT: b"text/plain;charset=utf-8",
        PLAIN: b"text/plain",
        PNG: b"image/png",
        FILES: b"text/uri-list",
        GNOME: b"x-special/gnome-copied-files",
        KDE: b"application/x-kde-cutselection",
        PORTAL: b"application/vnd.portal.filetransfer",
        SECRET: b"x-kde-passwordManagerHint",
    }
}

fn window(c: &RustConnection, root: u32) -> Result<u32> {
    let id = c.generate_id()?;
    c.create_window(
        0,
        id,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &CreateWindowAux::new()
            .event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY),
    )?
    .check()?;
    Ok(id)
}

pub struct Bridge {
    owner: Arc<Owner>,
    writer: std::thread::JoinHandle<()>,
    lease: u64,
    seen: Option<(u32, Option<Kind>)>,
}

impl Bridge {
    pub fn new(
        worker: &WorkerIdentity,
        interrupted: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<Self> {
        let owner = Arc::new(Owner::new(worker, interrupted)?);
        let work = owner.clone();
        let writer = std::thread::Builder::new()
            .name("work-clipboard".into())
            .spawn(move || work.serve())?;
        let lease = uuid::Uuid::new_v4().as_u64_pair().1;
        let bridge = Self {
            owner,
            writer,
            lease,
            seen: None,
        };
        bridge.check()?;
        Ok(bridge)
    }
    pub fn check(&self) -> Result<()> {
        ensure!(!self.writer.is_finished(), "private clipboard stopped");
        self.owner.check()
    }
    pub fn lease(&self) -> u64 {
        self.lease
    }

    pub fn revision(&mut self) -> Result<(u32, Option<Kind>)> {
        self.check()?;
        let (n, window) = self.owner.current()?;
        if let Some(seen) = self.seen
            && seen.0 == n
        {
            return Ok(seen);
        }
        // An unresponsive owner cannot prevent streaming. Only inspect the
        // offered types once per change, never the contents while polling.
        let kind = if window == 0 || window == self.owner.window {
            None
        } else {
            read::offer(&self.owner, window)
                .ok()
                .flatten()
                .map(|(kind, _)| kind)
        };
        self.check()?;
        let (now, _) = self.owner.current()?;
        if now != n {
            // The newer copy has not been inspected. Advancing the device to
            // that revision here would suppress its offer on the next poll.
            return Ok((n, None));
        }
        self.seen = Some((n, kind));
        Ok((n, kind))
    }

    pub fn copy(
        &mut self,
        expected: u32,
        kind: Kind,
        allowed: &dyn Fn() -> bool,
    ) -> Result<Payload> {
        self.check()?;
        let (n, window) = self.owner.current()?;
        ensure!(n == expected && window != 0 && window != self.owner.window);
        let (offered, target) =
            read::offer(&self.owner, window)?.context("no public clipboard format")?;
        ensure!(offered == kind && self.owner.current()? == (n, window) && allowed());
        self.check()?;
        ensure!(self.owner.current()? == (n, window));
        let result = read::copy(&self.owner, window, kind, target)?;
        self.check()?;
        ensure!(!fenced() && self.owner.current()? == (n, window));
        Ok(result)
    }

    pub fn paste(
        &mut self,
        expected: u32,
        data: Payload,
        allowed: &dyn Fn() -> bool,
    ) -> Result<u32> {
        self.check()?;
        let (revision, window) = self.owner.current()?;
        ensure!(revision == expected);
        // File names from the device are never part of a clipboard item.
        // Only a second, supervisor-generated write can supply actual paths.
        let mut files = None;
        let offer = if data.pending_files() {
            Offer::PendingFiles
        } else if data.kind == Kind::Files {
            ensure!(window == self.owner.window);
            let paths = bulk::into_paths(data)?;
            let uris = Bytes(crate::clipboard::uris(&paths));
            let gnome = Bytes(crate::clipboard::gnome_uris(&uris.0));
            files = Some(paths);
            Offer::Files { uris, gnome }
        } else {
            match &mut data.into_item()? {
                Item::Text(text) => Offer::Text(Bytes(std::mem::take(text).into_bytes())),
                Item::Image {
                    width,
                    height,
                    rgba,
                } => {
                    let mut image = clipboard_image::Image {
                        width: *width,
                        height: *height,
                        rgba: std::mem::take(rgba),
                    };
                    let png = clipboard_image::encode_png(&image);
                    wipe(&mut image.rgba);
                    Offer::Image(Bytes(png?))
                }
                Item::Files(_) => anyhow::bail!("expected a supervisor file list"),
            }
        };
        ensure!(allowed());
        self.check()?;
        if let Some(paths) = files {
            bulk::verify_files(&paths)?;
        }
        let revision = self.owner.replace(Change::Paste(expected, offer))?;
        self.check()?;
        ensure!(!fenced() && self.owner.current()? == (revision, self.owner.window));
        Ok(revision)
    }

    /// The fence arrives before the supervisor decides which upload can
    /// resume. A pending marker has no data and answers no selection request.
    pub fn revoke(&mut self) -> Result<()> {
        self.owner
            .replace(Change::Revoke)
            .inspect_err(|_| self.owner.stop())?;
        self.check()
    }

    pub fn clear_except_pending(&mut self, pending: Option<u32>) -> Result<()> {
        self.owner.replace(Change::Clear(pending))?;
        self.check()
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.owner.stop();
    }
}
