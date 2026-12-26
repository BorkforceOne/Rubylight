//! Tray state shared by the Windows icon and Linux StatusNotifierItem.
//! Release the state lock before calling either desktop or dispatching a notice.
use super::{app, refresh};
use butterpollo_session::tray::{
    Icon,
    status::{self, Item, Status, WorkStatus},
};

pub(super) mod notifications;
use notifications::{NOTICES, show_held};

pub(super) fn tooltip_text_with_work(
    summary: Option<&str>,
    status: Status,
    app: Option<&str>,
    work: Option<WorkStatus>,
) -> String {
    let Some(work) = work else {
        return match summary {
            Some(summary) => format!("Rubylight — {summary}"),
            None => format!("Rubylight — {}", status::header(status, app)),
        };
    };
    let work_line = status::work_header(work);
    match summary {
        Some(summary) => format!("Rubylight — {summary} · {work_line}"),
        None if status == Status::Idle => format!("Rubylight — {work_line}"),
        None => format!("Rubylight — {} · {work_line}", status::header(status, app)),
    }
}

#[derive(Default)]
pub(super) struct ShownState {
    icon: Icon,
    app: Option<String>,
    summary: Option<String>,
    failed: Option<String>,
    bitrate: Option<status::LiveBitrate>,
    pub(super) work: Option<WorkStatus>,
    update: Option<String>,
    problem: Option<String>,
}

impl ShownState {
    pub(super) fn quit_question(&self) -> String {
        match &self.app {
            Some(app) => format!("Quit {app}?"),
            None => "Quit the running app?".to_owned(),
        }
    }

    fn status(&self) -> Status {
        Status::from_icon(self.icon, self.failed.is_some() && self.failed == self.app)
    }
    /// What runs, without what needs a look.
    fn activity(&self) -> Status {
        status::badge_status(self.status(), self.work)
    }
    pub(super) fn badge_status(&self) -> Status {
        match self.activity() {
            Status::Idle if self.problem.is_some() => Status::Attention,
            activity => activity,
        }
    }
    /// Replacing the game releases its held notices. A summary or icon change only repaints.
    pub(super) fn set_app(
        &mut self,
        icon: Icon,
        app: Option<&str>,
        summary: Option<&str>,
    ) -> (bool, bool) {
        let changed = self.app.as_deref() != app;
        let repaint = changed || self.icon != icon || self.summary.as_deref() != summary;
        if changed {
            self.failed = None;
            self.app = app.map(str::to_owned);
        }
        if icon != Icon::Streaming {
            self.bitrate = None;
        }
        if repaint {
            self.icon = icon;
            self.summary = summary.map(str::to_owned);
        }
        (changed, repaint)
    }
    pub(super) fn set_work(&mut self, work: Option<WorkStatus>) -> bool {
        std::mem::replace(&mut self.work, work) != work
    }
    pub(super) fn set_update(&mut self, version: Option<&str>) -> bool {
        replace(&mut self.update, version)
    }
    pub(super) fn set_problem(&mut self, problem: Option<&str>) -> bool {
        replace(&mut self.problem, problem)
    }
    pub(super) fn set_live_bitrate(&mut self, bitrate: Option<status::LiveBitrate>) {
        self.bitrate = bitrate;
    }
    pub(super) fn set_launch_failed(&mut self, app: &str) {
        self.failed = Some(app.to_owned());
    }
    pub(super) fn tooltip(&self) -> String {
        let text = tooltip_text_with_work(
            self.summary.as_deref(),
            self.status(),
            self.app.as_deref(),
            self.work,
        );
        // Only at rest: what runs matters more, and the tooltip is short.
        if self.summary.is_some() || self.activity() != Status::Idle {
            return text;
        }
        match (&self.problem, &self.update) {
            (Some(problem), _) if self.work.is_none() => format!("Rubylight — {problem}"),
            (Some(problem), _) => format!("{text} · {problem}"),
            (None, Some(version)) => format!("{text} · version {version} is available"),
            (None, None) => text,
        }
    }
    pub(super) fn menu(&self, hide_controls: bool) -> Vec<Item> {
        let mut items = status::menu_with_work(
            self.status(),
            self.app.as_deref(),
            hide_controls,
            self.bitrate,
            self.work,
        );
        if let Some(version) = &self.update {
            status::name_update(&mut items, version);
        }
        if let Some(problem) = &self.problem {
            status::name_problem(&mut items, problem);
        }
        items
    }
}

fn replace(field: &mut Option<String>, text: Option<&str>) -> bool {
    if field.as_deref() == text {
        return false;
    }
    *field = text.map(str::to_owned);
    true
}

/// Show the running app and release any notices held by a previous game.
pub fn show_app(icon: Icon, name: Option<&str>, summary: Option<&str>) {
    let (changed, repaint) = app().set_app(icon, name, summary);
    if changed {
        let held = NOTICES.lock().unwrap().app_changed();
        show_held(held);
    }
    // Windows posts a refresh for every update. Linux only signals a changed item.
    if repaint || cfg!(target_os = "windows") {
        refresh();
    }
}
/// Show Workstation Mode status (`None` when inactive/absent) in the tray icon,
/// tooltip and menu without affecting gaming app state or launch notices.
/// Repaints only when the status changes.
pub fn show_workstation(work: Option<WorkStatus>) {
    let changed = app().set_work(work);
    if changed {
        refresh();
    }
}
/// Name the newer release `version` in the menu and tooltip, without a
/// notification; `None` once there is none.
pub fn show_update(version: Option<&str>) {
    let changed = app().set_update(version);
    if changed {
        refresh();
    }
}
/// Say `problem`, a sentence on what needs a look, instead of "Ready"; `None` once nothing does.
pub fn show_problem(problem: Option<&str>) {
    let changed = app().set_problem(problem);
    if changed {
        refresh();
    }
}
/// Update the live stream bitrate snapshot read when the tray menu opens.
/// Does not trigger a tray icon repaint (zero Win32 overhead when idle or streaming).
pub fn set_live_bitrate(bitrate: Option<status::LiveBitrate>) {
    app().set_live_bitrate(bitrate);
}
/// App `app` closed right after it started: the tray shows the error while it stays
/// the running app.
pub(super) fn launch_failed(name: &str) {
    app().set_launch_failed(name);
    refresh();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repaint_and_game_changes_are_independent() {
        let mut tray = ShownState::default();
        assert_eq!(tray.set_app(Icon::Idle, None, None), (false, false));
        assert_eq!(tray.set_app(Icon::Streaming, Some("A"), None), (true, true));
        assert_eq!(
            tray.set_app(Icon::Streaming, Some("A"), Some("Player")),
            (false, true)
        );
        assert_eq!(
            tray.set_app(Icon::Streaming, Some("A"), Some("Player")),
            (false, false)
        );
        tray.set_launch_failed("A");
        assert_eq!(tray.set_app(Icon::Paused, Some("A"), None), (false, true));
        assert_eq!(tray.status(), Status::Error);
        assert_eq!(tray.set_app(Icon::Paused, Some("B"), None), (true, true));
        assert_eq!(tray.status(), Status::Attention);
    }
    #[test]
    fn a_failed_launch_shows_while_its_app_still_runs() {
        let shown = |app: Option<&str>, failed: Option<&str>| {
            let icon = if app.is_some() {
                Icon::Streaming
            } else {
                Icon::Idle
            };
            let mut state = ShownState::default();
            state.set_app(icon, app, None);
            if let Some(name) = failed {
                state.set_launch_failed(name);
            }
            state.status()
        };
        assert_eq!(shown(Some("Game"), Some("Game")), Status::Error);
        assert_eq!(shown(Some("Other"), Some("Game")), Status::Streaming);
        assert_eq!(shown(None, Some("Game")), Status::Idle);
        assert_eq!(shown(Some("Game"), None), Status::Streaming);
    }
}
