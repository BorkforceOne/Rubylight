//! PC-only controls for the same provider that owns the Work session.
use crate::state::Shared;
use butterpollo_session::workstation::catalog::{LocalControl, LocalState};
use butterpollo_win_io::{
    hotkey::Hotkey,
    tray::{self, WorkStatus},
};
use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

fn control(host: &Shared) -> Option<&LocalControl> {
    host.workspaces.get()?.local_control()
}

// Both entry points call this on their own OS thread. Fence delivery
// immediately, even when the main loop is waiting for another operation.
pub(crate) fn disconnect(host: &Shared) {
    let Some(ticket) = control(host).and_then(LocalControl::interrupt) else {
        return;
    };
    if let Some(runtime) = host.work_runtime.get() {
        runtime.resources.services.interrupt();
        runtime.notify()
    }
    host.maintain_wake().notify_one();
    let weak = Arc::downgrade(host);
    if std::thread::Builder::new()
        .name("work-disconnect".into())
        .spawn(move || {
            let mut warned = false;
            while let Some(host) = weak.upgrade() {
                let Some(control) = control(&host) else { break };
                if control.disconnect(&ticket).is_ok() {
                    host.maintain_wake().notify_one();
                    tray::notify(
                        "Work disconnected",
                        "New connections need approval at this PC until Rubylight restarts.",
                    );
                    break;
                }
                if host.stop.load(Ordering::Acquire) || !control.disconnect_pending() {
                    break;
                }
                if !warned {
                    tray::notify(
                        "Work access blocked",
                        "Rubylight is still trying to finish disconnecting.",
                    );
                    warned = true;
                }
                drop(host);
                std::thread::sleep(Duration::from_secs(2));
            }
        })
        .is_err()
    {
        // A lost ticket deliberately leaves the profile closed.
        tray::notify(
            "Work access blocked",
            "Disconnect could not finish. Check the workstation at this PC.",
        );
    }
}

#[derive(Default)]
pub(crate) struct Owner {
    shortcut: Option<Hotkey>,
    audience: LocalState,
    next: Option<Instant>,
}

impl Owner {
    pub(crate) fn due(&self) -> Option<Instant> {
        self.next
    }

    pub(crate) fn poll(&mut self, host: &Shared) {
        let Some(control) = control(host) else { return };
        if self.next.is_none() {
            let weak = Arc::downgrade(host);
            // Ctrl + Alt + Shift + End. Never take over an existing shortcut.
            self.shortcut = Hotkey::register(0x23, 0x0002 | 0x0001 | 0x0004, move || {
                if let Some(host) = weak.upgrade() {
                    disconnect(&host);
                }
            })
            .ok();
            if self.shortcut.is_none() {
                tray::notify(
                    "Work shortcut unavailable",
                    "Use Disconnect Work in the tray menu.",
                );
            }
        }
        let stopping = control.disconnect_pending();
        self.next = Some(Instant::now() + Duration::from_secs(1));
        if let Some(state) = control.try_state() {
            if !stopping && state.joined_since(&self.audience) {
                tray::notify(
                    "Work connected",
                    "A device joined the workstation. Open the tray menu to disconnect everyone.",
                );
            }
            self.audience = state;
        } else if !stopping {
            // Preserve the last observation until we have a fresh one.
            return;
        }
        let status = WorkStatus {
            controller: self.audience.controller,
            viewers: self.audience.viewers,
            pending: self.audience.pending,
            stopping,
            approval_required: control.requires_local_approval(),
            shortcut: self.shortcut.is_some(),
        };
        tray::show_workstation(Some(status));
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        if self.next.is_some() {
            tray::show_workstation(None);
        }
    }
}
