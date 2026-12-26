//! What the host looks at before an app from the Store starts in Work, and what became of its
//! copies there. [`Starts`] decides; this asks Windows for the installed version, for copies that
//! are open at the PC and for how long a copy ran.
//!
//! The host asks instead of the worker because the answer is for the device, and because the
//! limited worker sees nothing of the PC's own session.

use super::super::store_apps::installed_program;
use super::approved::Program;
use super::service::{Process, WorkerLink};
use crate::process::{self, Lifetime};
use butterpollo_session::workstation::store_app::{
    StoreProgram,
    start::{Hold, Installed, Question, RunningCopy, Starts, Watch},
};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::MutexGuard,
    time::{Duration, Instant},
};

/// An app from the Store as this session opened it.
struct StoreApp {
    approved: PathBuf,
    held: StoreProgram,
    /// Open at the PC when the session began.
    was_open: bool,
}

/// The Store apps of the newest session. Empty without any.
#[derive(Default)]
pub(super) struct StoreApps {
    /// The PC's own Windows session.
    console: u32,
    apps: BTreeMap<u64, StoreApp>,
    starts: Starts<Lifetime>,
    /// The order the worker was given its programs in, all of them.
    order: Vec<u64>,
    /// These two outlive a session, which a start that fails ends.
    questions: BTreeMap<u64, Question>,
    said: Option<&'static str>,
}

impl Watch for Lifetime {
    fn lasted(&self) -> Option<Duration> {
        self.lasted()
    }
}

impl StoreApps {
    pub(super) fn new<'a>(
        console: u32,
        programs: impl Iterator<Item = (u64, &'a Program)>,
    ) -> Self {
        let apps: BTreeMap<_, _> = programs
            .filter(|(_, program)| program.held.is_some())
            .filter_map(|(id, program)| {
                let held = program.package.clone()?;
                let app = StoreApp {
                    approved: program.approved.clone(),
                    was_open: is_open(&held, console),
                    held,
                };
                Some((id, app))
            })
            .collect();
        Self {
            console,
            starts: Starts::new(apps.keys().copied()),
            apps,
            ..Default::default()
        }
    }

    fn may_start(&mut self, id: u64, device: &str) -> bool {
        let Some(app) = self.apps.get(&id) else {
            return true;
        };
        let installed = app.installed();
        let open_at_pc = installed == Installed::Same && is_open(&app.held, self.console);
        let answer = self
            .starts
            .ask(id, Instant::now(), installed, open_at_pc, device, &app.held);
        match self.starts.asked(id) {
            Some(asked) => self.questions.insert(id, asked),
            None => self.questions.remove(&id),
        };
        match answer {
            Ok(()) => true,
            Err(hold) => {
                tracing::info!(
                    application = id,
                    reason = hold.code(),
                    "Work holds back an app from the Microsoft Store"
                );
                false
            }
        }
    }

    fn looked(&mut self, processes: &[Process]) {
        let running: Vec<_> = processes
            .iter()
            .filter(|process| self.apps.contains_key(&process.app))
            .map(|process| RunningCopy {
                app: process.app,
                pid: process.pid,
                created: process.created,
                has_window: process.size.is_some(),
            })
            .collect();
        self.starts.looked(Instant::now(), &running, |copy| {
            Lifetime::watch(copy.pid, copy.created)
        });
    }
}

impl StoreApp {
    fn installed(&self) -> Installed {
        match installed_program(&self.approved).map(|found| found.into_package()) {
            Ok(Some(now)) if now == self.held => Installed::Same,
            Ok(_) => Installed::Updated,
            // A failed lookup cannot vouch for a package, even when its old file is held.
            Err(_) => Installed::Missing,
        }
    }
}

/// Whether the app runs in the PC's own Windows session, in any version.
fn is_open(app: &StoreProgram, console: u32) -> bool {
    let file = app.program.rsplit('\\').next().unwrap_or(&app.program);
    let Ok(processes) = process::processes() else {
        // Ask before opening a second copy if the PC cannot be inspected.
        return true;
    };
    processes
        .iter()
        .filter(|process| process.name.eq_ignore_ascii_case(file))
        .any(|process| {
            let pid = process.pid;
            let session = process::process_session(pid).ok();
            let path = process::image_path(pid);
            possibly_open(
                app,
                console,
                process.started,
                session,
                path.as_deref(),
                process::creation_time(pid),
            )
        })
}

/// A same-name process we couldn't identify may share the app's data. Recheck creation time
/// after the two lookups so a reused process number cannot rule out the original copy.
fn possibly_open(
    app: &StoreProgram,
    console: u32,
    started: u64,
    session: Option<u32>,
    path: Option<&str>,
    observed: u64,
) -> bool {
    if started == 0 || started != observed {
        return true;
    }
    session.is_none_or(|session| {
        session == console && path.is_none_or(|path| is_program_of(app, path))
    })
}

/// Whether `path` is this program of this package. The file name alone is nobody's proof.
fn is_program_of(app: &StoreProgram, path: &str) -> bool {
    StoreProgram::parse(path).is_some_and(|open| open.same_app(app))
}

impl WorkerLink {
    fn store_apps(&self) -> MutexGuard<'_, StoreApps> {
        self.6.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A session begins with these, or ends with none.
    pub(super) fn set_store_apps(&self, mut apps: StoreApps) {
        let mut current = self.store_apps();
        apps.questions = std::mem::take(&mut current.questions);
        apps.said = current.said;
        for (&id, asked) in &apps.questions {
            apps.starts.remember(id, asked.clone());
        }
        *current = apps;
    }

    pub(super) fn set_order(&self, ids: Vec<u64>) {
        self.store_apps().order = ids;
    }

    /// The program that the worker opens by itself: the first it was given and could open.
    pub fn first_app(&self) -> Option<u64> {
        let left_out = self.left_out();
        let order = self.store_apps().order.clone();
        order.into_iter().find(|id| !left_out.contains_key(id))
    }

    /// [`Self::first_app`] where it is an app from the Store.
    pub fn first_store_app(&self) -> Option<u64> {
        self.first_app()
            .filter(|id| self.store_apps().apps.contains_key(id))
    }

    /// Nobody was shown the question about `id`, so a tap on it is not yet the yes.
    pub fn unasked(&self, id: u64) {
        let mut store_apps = self.store_apps();
        store_apps.starts.unasked(id);
        store_apps.questions.remove(&id);
    }

    /// Keep the words for a first program that was just held back.
    pub fn hold_first(&self, id: u64) {
        let mut store_apps = self.store_apps();
        store_apps.said = store_apps.starts.take_held(id).map(Hold::message);
    }

    /// A first program that is gone again, started beside a copy at the PC.
    pub fn first_closed(&self, id: u64) {
        let mut store_apps = self.store_apps();
        if store_apps.starts.beside(id) {
            store_apps.said = Some(Hold::EndedOpenAtPc.message());
        }
    }

    pub fn forget_first_words(&self) {
        self.store_apps().said = None;
    }

    /// Why the program that Work opens by itself did not open, once.
    pub fn first_words(&self) -> Option<&'static str> {
        self.store_apps().said.take()
    }

    /// The package pinned by the live worker. The original setup entries have no open handles.
    pub(super) fn holds_package(&self, id: u64, installed: &StoreProgram) -> bool {
        self.store_apps()
            .apps
            .get(&id)
            .is_some_and(|app| &app.held == installed)
    }

    /// Whether the app was open at the PC when the session began.
    pub(super) fn was_open_at_pc(&self, id: u64) -> bool {
        self.store_apps()
            .apps
            .get(&id)
            .is_some_and(|app| app.was_open)
    }

    /// Whether `id` may start now. Asks a question back where one is due.
    pub fn may_start(&self, id: u64, device: &str) -> bool {
        self.store_apps().may_start(id, device)
    }

    pub fn has_started(&self, id: u64) {
        self.store_apps().starts.started(id, Instant::now());
    }

    /// Tell what the worker's list of running programs says about its Store apps.
    pub fn looked(&self, processes: &[Process]) {
        self.store_apps().looked(processes);
    }

    /// Whether every running app can start again once it is closed. An app that was updated
    /// meanwhile can't, and nobody should lose its window for that.
    pub fn may_restart(&self, processes: &[Process]) -> bool {
        let store_apps = self.store_apps();
        let changed = processes
            .iter()
            .filter_map(|process| Some((process.app, store_apps.apps.get(&process.app)?)))
            .find(|(_, app)| app.installed() != Installed::Same);
        if let Some((id, _)) = changed {
            tracing::warn!(
                application = id,
                "Work doesn't restart its apps: one from the Microsoft Store was updated"
            );
        }
        changed.is_none()
    }

    /// Why the app that was just asked for does not start, in words for the device.
    pub fn why_not_started(&self, id: u64) -> Option<&'static str> {
        Some(self.store_apps().starts.take_held(id)?.message())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nobody has this package, so Windows says that it is not installed.
    const GONE: &str =
        r"C:\Program Files\WindowsApps\Contoso.Gone_1.0.0.0_x64__8wekyb3d8bbwe\Gone.exe";

    fn link() -> WorkerLink {
        let app = StoreApp {
            approved: GONE.into(),
            held: StoreProgram::parse(GONE).unwrap(),
            was_open: true,
        };
        let link = WorkerLink::default();
        link.set_store_apps(StoreApps {
            console: process::current_session().unwrap(),
            starts: Starts::new([7]),
            apps: [(7, app)].into(),
            ..Default::default()
        });
        link
    }

    fn running(app: u64) -> Process {
        Process {
            app,
            pid: std::process::id(),
            created: process::creation_time(std::process::id()),
            size: None,
            additional: vec![],
        }
    }

    #[test]
    fn rehearsal_requires_the_package_version_pinned_for_this_session() {
        let link = link();
        let package = StoreProgram::parse(GONE).unwrap();
        assert!(link.holds_package(7, &package));
        assert!(!link.holds_package(8, &package));
        let updated = StoreProgram::parse(&GONE.replace("1.0.0.0", "2.0.0.0")).unwrap();
        assert!(!link.holds_package(7, &updated));
        link.set_store_apps(StoreApps::default());
        assert!(!link.holds_package(7, &package));
    }

    #[test]
    fn an_app_that_is_gone_is_held_back_with_a_reason_and_other_programs_never_are() {
        let link = link();
        assert!(!link.may_start(7, "tablet"));
        assert_eq!(link.why_not_started(7), Some(Hold::Missing.message()));
        assert_eq!(link.why_not_started(7), None, "told once");
        assert!(link.may_start(8, "tablet"));
        assert_eq!(link.why_not_started(8), None);
        // Nor is a window closed that could not open again.
        assert!(!link.may_restart(&[running(8), running(7)]));
        assert!(link.may_restart(&[running(8)]));
        // The next session begins without it.
        assert!(link.was_open_at_pc(7) && !link.was_open_at_pc(8));
        link.set_store_apps(StoreApps::default());
        assert!(link.may_start(7, "tablet") && !link.was_open_at_pc(7));
    }

    #[test]
    fn work_asks_about_the_program_it_would_open_by_itself() {
        let link = link();
        // Every approved program is open at the PC, so one of those comes first.
        link.set_order(vec![7]);
        assert_eq!(link.first_app(), Some(7));
        assert!(!link.may_start(7, "tablet"));
        link.hold_first(7);
        // The failed start ends the session, and the words still reach the device.
        link.set_store_apps(StoreApps::default());
        assert_eq!(link.first_words(), Some(Hold::Missing.message()));
        assert_eq!(link.first_words(), None, "told once");
    }

    #[test]
    fn a_program_that_is_not_open_at_the_pc_comes_first_and_needs_no_question() {
        let link = link();
        let mut ids = vec![7, 8];
        ids.sort_by_key(|id| link.was_open_at_pc(*id));
        link.set_order(ids);
        assert_eq!(link.first_app(), Some(8));
        assert!(link.may_start(8, "tablet"));
        link.leave_out([(8, None)].into());
        assert_eq!(link.first_app(), Some(7));
    }

    fn question(link: &WorkerLink) -> Question {
        let mut apps = link.store_apps();
        let package = StoreProgram::parse(GONE).unwrap();
        assert_eq!(
            apps.starts
                .ask(7, Instant::now(), Installed::Same, true, "tablet", &package),
            Err(Hold::OpenAtPc)
        );
        let question = apps.starts.asked(7).unwrap();
        apps.questions.insert(7, question.clone());
        question
    }

    #[test]
    fn only_a_store_app_is_asked_about_and_an_unread_question_is_dropped() {
        let link = link();
        link.set_order(vec![8, 7]);
        assert_eq!(link.first_store_app(), None, "8 is no app from the Store");
        link.set_order(vec![7, 8]);
        assert_eq!(link.first_store_app(), Some(7));
        question(&link);
        link.unasked(7);
        assert!(link.store_apps().questions.is_empty());
    }

    #[test]
    fn a_question_stays_when_the_session_that_asked_it_ends() {
        let link = link();
        let asked = question(&link);
        link.set_store_apps(StoreApps::default());
        let again = StoreApps {
            starts: Starts::new([7]),
            ..Default::default()
        };
        link.set_store_apps(again);
        assert_eq!(link.store_apps().starts.asked(7), Some(asked));
    }

    #[test]
    fn only_a_resolved_different_copy_can_skip_the_shared_data_question() {
        let app = StoreProgram::parse(GONE).unwrap();
        let other = Some(r"C:\Tools\Gone.exe");
        assert!(possibly_open(&app, 1, 0, Some(1), other, 0));
        assert!(possibly_open(&app, 1, 5, None, other, 5));
        assert!(possibly_open(&app, 1, 5, Some(1), None, 5));
        assert!(possibly_open(&app, 1, 5, Some(1), other, 6));
        assert!(possibly_open(&app, 1, 5, Some(1), Some(GONE), 5));
        assert!(!possibly_open(&app, 1, 5, Some(1), other, 5));
        assert!(!possibly_open(&app, 1, 5, Some(2), Some(GONE), 5));
    }

    #[test]
    fn only_the_same_program_of_the_same_package_counts_as_the_app() {
        let app = StoreProgram::parse(GONE).unwrap();
        let apps = r"C:\Program Files\WindowsApps";
        for version in ["1.0.0.0", "2.0.0.0"] {
            let path = format!(r"{apps}\Contoso.Gone_{version}_x64__8wekyb3d8bbwe\Gone.exe");
            assert!(is_program_of(&app, &path), "{path}");
        }
        for other in [
            r"C:\Tools\Gone.exe".into(),
            format!(r"{apps}\Contoso.Other_1.0.0.0_x64__8wekyb3d8bbwe\Gone.exe"),
            format!(r"{apps}\Contoso.Gone_1.0.0.0_x64__abcdefghjkmnp\Gone.exe"),
            format!(r"{apps}\Contoso.Gone_1.0.0.0_x64__8wekyb3d8bbwe\Helper.exe"),
        ] {
            assert!(!is_program_of(&app, &other), "{other}");
        }
    }
}
