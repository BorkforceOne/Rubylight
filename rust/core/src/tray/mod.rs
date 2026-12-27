//! Tray state shared by the Windows icon and Linux StatusNotifierItem.
//! Release the state lock before calling either desktop or dispatching a notice.
use super::{app, refresh};
use butterpollo_session::tray::{
    Icon, QuitGame,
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
    app: Option<(String, QuitGame)>,
    summary: Option<String>,
    failed: Option<QuitGame>,
    bitrate: Option<status::LiveBitrate>,
    pub(super) work: Option<WorkStatus>,
    update: Option<String>,
    problem: Option<String>,
}

impl ShownState {
    fn displayed(&self) -> Option<(&str, QuitGame)> {
        self.app.as_ref().map(|(name, game)| (name.as_str(), *game))
    }

    /// The menu may already be stale before its confirmation opens.
    pub(super) fn quit_question(&self, game: Option<QuitGame>) -> Option<String> {
        let (name, shown) = self.displayed()?;
        (Some(shown) == game).then(|| format!("Quit {name}?"))
    }

    fn status(&self) -> Status {
        Status::from_icon(
            self.icon,
            self.displayed()
                .is_some_and(|(_, game)| self.failed == Some(game)),
        )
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
        app: Option<(&str, QuitGame)>,
        summary: Option<&str>,
    ) -> (bool, bool) {
        let changed = self.displayed() != app;
        let repaint = changed || self.icon != icon || self.summary.as_deref() != summary;
        if changed {
            self.failed = self
                .failed
                .filter(|failed| app.is_some_and(|(_, game)| *failed == game));
            self.app = app.map(|(name, game)| (name.to_owned(), game));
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
    pub(super) fn set_launch_failed(&mut self, game: QuitGame) {
        self.failed = Some(game);
    }
    pub(super) fn tooltip(&self) -> String {
        let text = tooltip_text_with_work(
            self.summary.as_deref(),
            self.status(),
            self.displayed().map(|(name, _)| name),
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
            self.displayed(),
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
pub fn show_app(icon: Icon, shown: Option<(&str, QuitGame)>, summary: Option<&str>) {
    let (changed, repaint) = app().set_app(icon, shown, summary);
    if changed {
        let held = NOTICES
            .lock()
            .unwrap()
            .app_changed(shown.map(|(_, game)| game));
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
/// A game closed right after it started: the tray shows the error while it stays
/// the running app.
pub(super) fn launch_failed(game: QuitGame) {
    app().set_launch_failed(game);
    refresh();
}

#[cfg(test)]
mod tests {
    use super::*;
    use butterpollo_session::tray::TEST_GAME;

    const RETURNED: QuitGame = QuitGame {
        returns: 1,
        ..TEST_GAME
    };

    #[test]
    fn a_launch_notice_can_only_quit_the_reported_game() {
        use butterpollo_session::tray::NoticeAction;
        let notice = |game| notifications::launch_failure("Game", 1, game);
        assert_eq!(notice(None).action, None);
        assert_eq!(
            notice(Some(RETURNED)).action,
            Some(NoticeAction::QuitApp(RETURNED))
        );
    }

    #[test]
    fn a_quit_question_must_still_name_the_game_on_the_menu() {
        use butterpollo_session::tray::Action;
        let mut tray = ShownState::default();
        assert_eq!(tray.quit_question(None), None);
        tray.set_app(Icon::Streaming, Some(("Game", TEST_GAME)), None);
        let menu = tray.menu(false);
        let game = menu.iter().find_map(|item| match item {
            Item::Entry {
                action: Action::QuitApp(game),
                enabled: true,
                ..
            } => *game,
            _ => None,
        });
        assert_eq!(game, Some(TEST_GAME));
        assert_eq!(tray.quit_question(game).as_deref(), Some("Quit Game?"));
        assert!(
            tray.set_app(Icon::Streaming, Some(("Game", RETURNED)), None)
                .0
        );
        assert_eq!(tray.quit_question(game), None);
        assert_eq!(tray.quit_question(None), None);
        assert!(tray.quit_question(Some(RETURNED)).is_some());
    }

    #[test]
    fn repaint_and_game_changes_are_independent() {
        let mut tray = ShownState::default();
        assert_eq!(tray.set_app(Icon::Idle, None, None), (false, false));
        assert_eq!(
            tray.set_app(Icon::Streaming, Some(("A", TEST_GAME)), None),
            (true, true)
        );
        assert_eq!(
            tray.set_app(Icon::Streaming, Some(("A", TEST_GAME)), Some("Player")),
            (false, true)
        );
        assert_eq!(
            tray.set_app(Icon::Streaming, Some(("A", TEST_GAME)), Some("Player")),
            (false, false)
        );
        tray.set_launch_failed(TEST_GAME);
        assert_eq!(
            tray.set_app(Icon::Paused, Some(("A", TEST_GAME)), None),
            (false, true)
        );
        assert_eq!(tray.status(), Status::Error);
        assert_eq!(
            tray.set_app(Icon::Paused, Some(("B", RETURNED)), None),
            (true, true)
        );
        assert_eq!(tray.status(), Status::Attention);
    }
    #[test]
    fn a_failed_launch_shows_while_its_app_still_runs() {
        let shown = |app: Option<QuitGame>, failed: Option<QuitGame>| {
            let icon = if app.is_some() {
                Icon::Streaming
            } else {
                Icon::Idle
            };
            let mut state = ShownState::default();
            state.set_app(icon, app.map(|game| ("Game", game)), None);
            if let Some(game) = failed {
                state.set_launch_failed(game);
            }
            state.status()
        };
        assert_eq!(shown(Some(TEST_GAME), Some(TEST_GAME)), Status::Error);
        assert_eq!(shown(Some(RETURNED), Some(TEST_GAME)), Status::Streaming);
        assert_eq!(shown(None, Some(TEST_GAME)), Status::Idle);
        assert_eq!(shown(Some(TEST_GAME), None), Status::Streaming);
    }
}
