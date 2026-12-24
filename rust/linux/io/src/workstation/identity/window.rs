//! Top-level X11 windows owned by an approved process in one private Xvfb.
//! XRes supplies the PID. Neither client-supplied names, _NET_WM_PID nor the
//! window manager's writable list can authorize capture.

use super::{BoundProcess, WorkerIdentity};
use anyhow::{Context, Result, ensure};
use rubylight_linux_desktop::windows::x11_owner;
use std::{cell::Cell, sync::Arc};
use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask};

mod snapshot;
use snapshot::{Client, Snapshot};

#[derive(Default)]
pub struct ApplicationWindows {
    pub main: Vec<BoundWindow>,
    pub dialogs: Vec<BoundWindow>,
    pub unproven: Vec<usize>,
}

pub struct BoundWindow {
    worker: WorkerIdentity,
    process: BoundProcess,
    snapshot: Arc<Snapshot>,
    client: Client,
    retired: Cell<bool>,
    dialogs: Cell<Option<(u64, Option<usize>)>>,
}

impl WorkerIdentity {
    pub fn application_windows(&self, process: &BoundProcess) -> Result<ApplicationWindows> {
        self.recheck_process(process)?;
        let snapshot = Arc::new(Snapshot::new(self)?);
        let mut result = ApplicationWindows::default();
        for window in snapshot.clients(process.pid())? {
            match snapshot.pin(window, process.pid()) {
                Ok(client) => {
                    let entries = if client.transient.is_some() {
                        &mut result.dialogs
                    } else {
                        &mut result.main
                    };
                    entries.push(BoundWindow {
                        worker: self.clone(),
                        process: process.clone(),
                        snapshot: snapshot.clone(),
                        client,
                        retired: Cell::new(false),
                        dialogs: Cell::new(None),
                    });
                }
                Err(_) => result.unproven.push(window as usize),
            }
        }
        self.recheck_process(process)?;
        Ok(result)
    }

    pub fn application_window(&self, process: &BoundProcess) -> Result<BoundWindow> {
        let mut windows = self.application_windows(process)?;
        ensure!(
            windows.main.len() == 1 && windows.dialogs.is_empty() && windows.unproven.is_empty(),
            "a unique application window is required"
        );
        let window = windows.main.remove(0);
        window.recheck()?;
        Ok(window)
    }

    pub fn bind_window(&self, process: &BoundProcess, handle: usize) -> Result<BoundWindow> {
        let windows = self.application_windows(process)?;
        let window = windows
            .main
            .into_iter()
            .chain(windows.dialogs)
            .find(|window| window.handle() == handle)
            .context("unverified workstation window")?;
        window.recheck()?;
        Ok(window)
    }

    pub fn desktop_foreground(&self) -> Result<BoundWindow> {
        self.recheck()?;
        let snapshot = Snapshot::new(self)?;
        let (window, pid) = snapshot.focus()?;
        let process = self.bind_process(pid)?;
        let pin = self.bind_window(&process, window as usize)?;
        ensure!(
            snapshot.focus()? == (window, pid),
            "foreground window changed"
        );
        pin.recheck()?;
        Ok(pin)
    }

    pub fn terminal_window(
        &self,
        host: &BoundProcess,
        shell: &BoundProcess,
    ) -> Result<BoundWindow> {
        self.recheck_process(shell)?;
        let window = self.application_window(host)?;
        ensure!(
            crate::process::stat(shell.pid()).is_some_and(|s| s.parent == host.pid()),
            "terminal lost its shell"
        );
        self.recheck_process(shell)?;
        window.recheck()?;
        Ok(window)
    }
}

impl BoundWindow {
    pub fn worker(&self) -> &WorkerIdentity {
        &self.worker
    }

    pub fn recheck_application(&self, worker: &WorkerIdentity) -> Result<()> {
        self.recheck_worker(worker)?;
        let fresh = worker.application_window(&self.process)?;
        ensure!(fresh.client == self.client, "application selection changed");
        self.recheck()
    }

    pub fn recheck_worker(&self, worker: &WorkerIdentity) -> Result<()> {
        if self.worker.display() != worker.display() {
            self.retired.set(true);
            anyhow::bail!("private desktop changed");
        }
        worker.recheck_process(&self.process)?;
        self.recheck()
    }

    pub fn recheck(&self) -> Result<()> {
        ensure!(!self.retired.replace(true), "workstation window retired");
        self.worker.recheck_process(&self.process)?;
        let generation = self.snapshot.check(&self.client)?;
        if let Some((prior, known)) = self.dialogs.get()
            && prior != generation
        {
            let open = self.blocker()?;
            ensure!(
                open.is_none() || open == known,
                "a dialog opened over the window"
            );
            self.dialogs.set(Some((generation, open)));
        }
        self.worker.recheck_process(&self.process)?;
        self.retired.set(false);
        Ok(())
    }

    fn blocker(&self) -> Result<Option<usize>> {
        for window in self.snapshot.clients(self.pid())?.into_iter().rev() {
            if window != self.client.id && self.snapshot.transient(window)? == Some(self.client.id)
            {
                return Ok(Some(window as usize));
            }
        }
        Ok(None)
    }

    pub fn follow_dialogs(&self, known: impl FnOnce(Option<usize>) -> Option<usize>) {
        if self.dialogs.get().is_none() {
            // Check the first result too. A dialog the viewer hasn't seen
            // retires the picture once, triggering a fresh window list.
            match self.blocker() {
                Ok(open) => self.dialogs.set(Some((0, known(open)))),
                Err(_) => self.retired.set(true),
            }
        }
    }

    pub fn instance(&self) -> [u64; 3] {
        [
            u64::from(self.client.id),
            u64::from(self.pid()),
            self.process.creation_stamp(),
        ]
    }
    pub fn handle(&self) -> usize {
        self.client.id as usize
    }
    pub fn pid(&self) -> u32 {
        self.process.pid()
    }
    pub fn audio_process(&self) -> Result<crate::process::AudioProcess> {
        self.recheck()?;
        let process =
            crate::process::AudioProcess::open(butterpollo_session::audio_scope::Identity {
                pid: self.pid(),
                started: self.process.creation_stamp(),
            })?;
        self.recheck()?;
        Ok(process)
    }
    pub fn client_origin(&self) -> (i32, i32) {
        self.client.origin
    }
    pub fn dpi(&self) -> u32 {
        96
    }
    pub fn size(&self) -> (u32, u32) {
        self.client.size
    }

    /// Ask this exact client to close. Never kill its process, use the
    /// foreground window, or send a close to a reused XID.
    pub fn request_close(&self) -> Result<()> {
        self.recheck()?;
        let c = &self.snapshot.connection;
        let window = self.client.id;
        let protocols = c.intern_atom(true, b"WM_PROTOCOLS")?;
        let delete = c.intern_atom(true, b"WM_DELETE_WINDOW")?;
        let protocols = protocols.reply()?.atom;
        let delete = delete.reply()?.atom;
        ensure!(protocols != 0 && delete != 0);
        // Only this connection may issue X requests while the server is
        // grabbed. The watcher is on it too, so no client can replace the
        // window between the final lifetime check and SendEvent.
        c.grab_server()?.check()?;
        let sent = (|| -> Result<()> {
            let atoms = c
                .get_property(false, window, protocols, AtomEnum::ATOM, 0, 256)?
                .reply()?;
            ensure!(
                atoms
                    .value32()
                    .is_some_and(|mut list| list.any(|id| id == delete)),
                "window cannot close gracefully"
            );
            ensure!(x11_owner(c, window)? == self.pid() && !self.process.exited()?);
            self.snapshot.check(&self.client)?;
            let message = ClientMessageEvent::new(32, window, protocols, [delete, 0, 0, 0, 0]);
            c.send_event(false, window, EventMask::NO_EVENT, message)?
                .check()?;
            Ok(())
        })();
        c.ungrab_server()?.check()?;
        sent
    }
}
