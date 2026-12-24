//! Pin a Linux window to this launch and a live process, including across workspace changes.
use super::{BTreeSet, Processes, Session, Shared};
use butterpollo_media_policy::app_window::Candidate;
use butterpollo_session::audio_scope::Identity;
use butterpollo_win_io::process::{PinnedProcess, creation_time};

pub(super) struct Owners {
    generation: Option<String>,
    selected: Option<(u64, PinnedProcess)>,
    detached: bool,
    scanned: bool,
}
impl Owners {
    pub(super) fn new(h: &Shared, s: &Session) -> Self {
        let generation = h
            .current_app
            .lock()
            .unwrap()
            .as_ref()
            .filter(|app| app.id == s.launch.app_id)
            .map(|app| app.generation.clone());
        Self {
            generation,
            selected: None,
            detached: false,
            scanned: false,
        }
    }

    /// A name refines the launch tree. Only an explicitly detached command or
    /// desktop may select a process outside it, never a failed process scan.
    pub(super) fn scan(
        &mut self,
        h: &Shared,
        s: &Session,
        named: bool,
    ) -> (Option<BTreeSet<u32>>, Processes) {
        self.scanned = false;
        let Ok(processes) = crate::process::session_processes() else {
            return Default::default();
        };
        let tree = {
            let current = h.current_app.lock().unwrap();
            let Some(app) = current.as_ref().filter(|app| {
                app.id == s.launch.app_id && Some(&app.generation) == self.generation.as_ref()
            }) else {
                return Default::default();
            };
            if app.has_game_process() {
                let Ok(tree) = app.window_processes_in(&processes) else {
                    return Default::default();
                };
                Some(tree)
            } else {
                None
            }
        };
        if self.selected.is_none() {
            self.detached = tree.is_none();
        }
        self.scanned = true;
        let allowed = processes
            .into_iter()
            .filter(|p| {
                p.started != 0
                    && tree
                        .as_ref()
                        .map_or(self.detached && named, |ids| ids.contains(&p.pid))
            })
            .map(|p| (p.pid, p))
            .collect();
        (tree, allowed)
    }

    pub(super) fn allows(&self, window: &Candidate, processes: &Processes) -> bool {
        let Some(p) = processes.get(&window.pid) else {
            return false;
        };
        if let Some((id, owner)) = &self.selected {
            if owner.identity.pid == p.pid {
                return owner.identity.started == p.started
                    && owner.alive()
                    && (!window.minimized || *id == window.id);
            }
            if self.detached {
                return false;
            }
        }
        !window.minimized && creation_time(p.pid) == p.started
    }

    /// Test the raw snapshot before title, visibility and process filters. A
    /// launcher renaming a live window is not a request to show the desktop.
    pub(super) fn missing(&self, windows: &[Candidate]) -> bool {
        self.selected.as_ref().is_some_and(|(id, owner)| {
            !windows
                .iter()
                .any(|w| w.id == *id && w.pid == owner.identity.pid)
        })
    }

    /// A partial list (for instance GNOME's current workspace) can prove
    /// presence. Only a complete scan or process exit can prove absence.
    pub(super) fn confirm(
        &mut self,
        picked: Option<&Candidate>,
        processes: &Processes,
        absent: bool,
    ) -> bool {
        let Some(window) = picked else {
            return (absent && self.scanned)
                || self
                    .selected
                    .as_ref()
                    .is_none_or(|(_, owner)| !owner.alive());
        };
        if let Some((id, owner)) = &mut self.selected
            && owner.identity.pid == window.pid
        {
            *id = window.id;
            return owner.alive();
        }
        let Some(process) = processes.get(&window.pid) else {
            return false;
        };
        let Ok(owner) = PinnedProcess::open(Identity {
            pid: process.pid,
            started: process.started,
        }) else {
            return false;
        };
        self.selected = Some((window.id, owner));
        true
    }
}
