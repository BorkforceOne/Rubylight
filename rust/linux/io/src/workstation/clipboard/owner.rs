//! XFixes updates and selection requests share one ordered connection.
//! One reader at a time drains it, including at the point of publication.
use super::{Atoms, Bytes, WorkerIdentity, window};
use anyhow::{Context, Result, ensure};
use rustix::{
    event::{PollFd, PollFlags, poll},
    net::{Shutdown, shutdown},
};
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicBool, Ordering},
};
use x11rb::{
    connection::Connection,
    protocol::{
        Event,
        xfixes::{ConnectionExt as _, SelectionEventMask},
        xproto::{
            AtomEnum, ConnectionExt as _, EventMask, PropMode, SELECTION_NOTIFY_EVENT,
            SelectionNotifyEvent, SelectionRequestEvent,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

pub(super) enum Offer {
    PendingFiles,
    Text(Bytes),
    Image(Bytes),
    Files { uris: Bytes, gnome: Bytes },
}

pub(super) enum Change {
    Paste(u32, Offer),
    Clear(Option<u32>),
    Revoke,
}

struct Selection {
    revision: u32,
    owner: u32,
    published: Option<Offer>,
}

pub(super) struct Owner {
    pub worker: WorkerIdentity,
    pub window: u32,
    pub atoms: Atoms,
    c: RustConnection,
    selection: Mutex<Selection>,
    stopped: AtomicBool,
    interrupted: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl Owner {
    pub fn new(
        worker: &WorkerIdentity,
        interrupted: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<Self> {
        worker.recheck()?;
        let (c, root) = worker.display().connect()?;
        let window = window(&c, root)?;
        c.xfixes_query_version(5, 0)?.reply()?;
        let atoms = Atoms::new(&c)?.reply()?;
        let mask = SelectionEventMask::SET_SELECTION_OWNER
            | SelectionEventMask::SELECTION_CLIENT_CLOSE
            | SelectionEventMask::SELECTION_WINDOW_DESTROY;
        for selection in [atoms.CLIPBOARD, atoms.CLIPBOARD_MANAGER] {
            c.xfixes_select_selection_input(window, selection, mask)?
                .check()?;
        }
        ensure!(
            c.get_selection_owner(atoms.CLIPBOARD_MANAGER)?
                .reply()?
                .owner
                == 0,
            "private clipboard manager present"
        );
        let owner = c.get_selection_owner(atoms.CLIPBOARD)?.reply()?.owner;
        let this = Self {
            worker: worker.clone(),
            window,
            atoms,
            c,
            selection: Mutex::new(Selection {
                revision: 1,
                owner,
                published: None,
            }),
            stopped: AtomicBool::new(false),
            interrupted,
        };
        this.current()?;
        Ok(this)
    }

    pub fn check(&self) -> Result<()> {
        ensure!(
            !self.stopped.load(Ordering::Acquire),
            "private clipboard retired"
        );
        self.worker.recheck()
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        let _ = shutdown(self.c.stream(), Shutdown::Both);
    }

    pub fn serve(&self) {
        let mut fds = [PollFd::new(self.c.stream(), PollFlags::IN)];
        while poll(&mut fds, None).is_ok() && fds[0].revents() == PollFlags::IN {
            if self.lock(true).is_err() {
                break;
            }
        }
        self.stop()
    }

    fn lock(&self, serve: bool) -> Result<MutexGuard<'_, Selection>> {
        let mut state = self
            .selection
            .lock()
            .map_err(|_| anyhow::anyhow!("clipboard owner stopped"))?;
        self.check()?;
        self.drain(&mut state, serve)?;
        Ok(state)
    }

    fn drain(&self, state: &mut Selection, serve: bool) -> Result<()> {
        // Consuming even one untrusted ownership event must retire the
        // lease, regardless of which thread happened to read it first.
        self.events(state, serve).inspect_err(|_| self.stop())
    }

    fn events(&self, state: &mut Selection, serve: bool) -> Result<()> {
        // Count every server notice, including a re-copy by the same window.
        // Never let an unbounded queue of requests hold up worker commands.
        let mut budget = 64 * 1024 * 1024;
        for _ in 0..256 {
            let Some(event) = self.c.poll_for_event()? else {
                return Ok(());
            };
            if !event.server_generated() {
                continue;
            }
            match event {
                Event::XfixesSelectionNotify(e) => {
                    ensure!(
                        e.selection == self.atoms.CLIPBOARD,
                        "private clipboard manager appeared"
                    );
                    state.revision = state
                        .revision
                        .checked_add(1)
                        .context("clipboard revision exhausted")?;
                    state.owner = e.owner;
                    state.published = None;
                }
                Event::SelectionRequest(e)
                    if e.owner == self.window && e.selection == self.atoms.CLIPBOARD =>
                {
                    self.check()?;
                    // The service loop's fence is thread-local. Check the same
                    // socket here even when it is blocked in another operation.
                    let offer = state
                        .published
                        .as_ref()
                        .filter(|_| serve && !(self.interrupted)());
                    self.answer(e, offer, &mut budget)?;
                }
                Event::DestroyNotify(_) | Event::Error(_) => {
                    anyhow::bail!("private clipboard window lost")
                }
                _ => {}
            }
        }
        anyhow::bail!("private clipboard changing too quickly")
    }

    pub fn current(&self) -> Result<(u32, u32)> {
        let mut state = self.lock(true)?;
        self.c.sync()?;
        self.drain(&mut state, true)?;
        Ok((state.revision, state.owner))
    }

    pub fn replace(&self, change: Change) -> Result<u32> {
        let mut state = self.lock(false)?;
        if !matches!(change, Change::Paste(..)) && state.published.is_none() {
            return Ok(state.revision);
        }
        let c = &self.c;
        // Only local, pre-authorized X requests under the grab. No callback,
        // other connection or selection conversion may run inside it.
        c.grab_server()?.check()?;
        let result = (|| -> Result<u32> {
            self.drain(&mut state, false)?;
            self.check()?;
            let old = state.revision;
            let pending =
                matches!(state.published, Some(Offer::PendingFiles)) && state.owner == self.window;
            let (next, payload) = match change {
                Change::Paste(expected, offer) => {
                    ensure!(
                        old == expected && !super::fenced() && !(self.interrupted)(),
                        "clipboard changed before paste"
                    );
                    if matches!(offer, Offer::Files { .. }) {
                        ensure!(pending, "upload no longer owns its clipboard marker");
                    }
                    (self.window, Some(offer))
                }
                Change::Revoke if pending => return Ok(old),
                Change::Clear(Some(n)) if pending && old == n => return Ok(old),
                Change::Revoke | Change::Clear(_) => {
                    if state.published.is_none() {
                        return Ok(old);
                    }
                    ensure!(state.owner == self.window);
                    (0, None)
                }
            };
            c.set_selection_owner(next, self.atoms.CLIPBOARD, x11rb::CURRENT_TIME)?
                .check()?;
            self.drain(&mut state, false)?;
            ensure!(
                state.owner == next && state.revision > old,
                "private clipboard ownership uncertain"
            );
            state.published = payload;
            Ok(state.revision)
        })();
        c.ungrab_server()?.check()?;
        self.drain(&mut state, true)?;
        result
    }

    fn answer(
        &self,
        request: SelectionRequestEvent,
        offer: Option<&Offer>,
        budget: &mut usize,
    ) -> Result<()> {
        let property = if request.property == 0 {
            request.target
        } else {
            request.property
        };
        let success = offer.is_some_and(|item| {
            self.publish(request.requestor, property, request.target, item, budget)
                .is_ok()
        });
        let event = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property: if success { property } else { 0 },
        };
        // A requester may have closed while its data was being prepared.
        self.c
            .send_event(false, request.requestor, EventMask::NO_EVENT, event)?
            .ignore_error();
        self.c.flush()?;
        Ok(())
    }

    fn publish(
        &self,
        to: u32,
        property: u32,
        target: u32,
        item: &Offer,
        budget: &mut usize,
    ) -> Result<()> {
        let a = self.atoms;
        let (types, data): (&[u32], &Bytes) = match item {
            Offer::PendingFiles => anyhow::bail!("private marker"),
            Offer::Text(text) => (&[a.TARGETS, a.SECRET, a.UTF8_STRING, a.TEXT, a.PLAIN], text),
            Offer::Image(png) => (&[a.TARGETS, a.SECRET, a.PNG], png),
            Offer::Files { uris, gnome } => (
                &[a.TARGETS, a.SECRET, a.FILES, a.GNOME],
                if target == a.GNOME { gnome } else { uris },
            ),
        };
        ensure!(types.contains(&target) && to != self.window);
        let c = &self.c;
        if target == a.TARGETS {
            c.change_property32(PropMode::REPLACE, to, property, AtomEnum::ATOM, types)?
                .check()?;
        } else {
            // Assemble large selections in bounded X requests before
            // notifying the client. No partially written result is announced.
            let bytes: &[u8] = if target == a.SECRET {
                b"secret"
            } else {
                &data.0
            };
            *budget = budget
                .checked_sub(bytes.len())
                .context("clipboard byte limit")?;
            let mut mode = PropMode::REPLACE;
            for part in bytes.chunks(240 * 1024) {
                ensure!(!(self.interrupted)());
                c.change_property8(mode, to, property, target, part)?
                    .check()?;
                mode = PropMode::APPEND;
            }
        }
        Ok(())
    }
}
