//! Follow a game window when Playnite has no connector. These observations can
//! keep a stream alive, never authorize killing a process or changing its files.
use butterpollo_session::steam::Process;
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct Handoff {
    menu: Option<u32>,
    game: Option<(u32, u64)>,
}

impl Handoff {
    pub(super) fn playing(&self) -> bool {
        self.game.is_some()
    }

    /// The menu may close after starting a game. Its child can still need
    /// focus, while a game handed off through a store must own the front itself.
    pub(super) fn observe(
        &mut self,
        processes: &[Process],
        baseline: &HashSet<(u32, u64)>,
        front: Option<u32>,
        visible: impl Fn(u32) -> bool,
    ) -> Option<u32> {
        let menu = processes
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case("Playnite.FullscreenApp.exe"));
        if let Some(p) = menu {
            self.menu = Some(p.pid);
        }
        let parent = self.menu?;
        if self
            .game
            .is_some_and(|id| processes.iter().any(|p| (p.pid, p.started) == id))
        {
            return None;
        }
        self.game = None;
        let candidate = processes.iter().find(|p| {
            let child = p.parent == parent;
            (child || (menu.is_none() && front == Some(p.pid)))
                && p.started != 0
                && !baseline.contains(&(p.pid, p.started))
                && !p.name.to_ascii_lowercase().starts_with("playnite.")
                && !p.name.eq_ignore_ascii_case("PickerHost.exe")
                && crate::process::watches_program(&p.name)
                && (front == Some(p.pid) || visible(p.pid))
        })?;
        self.game = Some((candidate.pid, candidate.started));
        // Never pull an unrelated window forward or fight an Alt-Tab.
        (front == Some(parent) && candidate.parent == parent).then_some(candidate.pid)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, parent: u32, name: &str) -> Process {
        Process {
            pid,
            parent,
            started: 100,
            name: name.into(),
        }
    }

    #[test]
    fn only_a_new_visible_child_can_take_focus_and_only_once() {
        let mut watch = Handoff::default();
        let baseline = HashSet::from([(18, 100)]);
        let processes = [
            process(3, 0, "Playnite.FullscreenApp.exe"),
            process(17, 3, "Playnite.BrowserProcess.exe"),
            process(18, 3, "Other.exe"),
            process(19, 3, "Blue.exe"),
        ];
        assert_eq!(
            watch.observe(&processes, &baseline, Some(3), |_| false),
            None
        );
        assert!(!watch.playing());
        assert_eq!(
            watch.observe(&processes, &baseline, Some(3), |_| true),
            Some(19)
        );
        assert_eq!(
            watch.observe(&processes, &baseline, Some(3), |_| true),
            None
        );
        watch.observe(&processes[3..], &baseline, Some(18), |_| false);
        assert!(watch.playing());
        let mut reused = process(19, 0, "Other.exe");
        reused.started += 1;
        watch.observe(&[reused], &baseline, Some(18), |_| true);
        assert!(!watch.playing());
    }

    #[test]
    fn a_new_foreground_game_can_come_from_a_store_when_the_menu_disappears() {
        let mut watch = Handoff::default();
        let baseline = HashSet::from([(12, 100)]);
        watch.observe(
            &[process(3, 0, "Playnite.FullscreenApp.exe")],
            &baseline,
            Some(3),
            |_| true,
        );
        watch.observe(
            &[process(12, 0, "Existing.exe")],
            &baseline,
            Some(12),
            |_| true,
        );
        assert!(!watch.playing());
        assert_eq!(
            watch.observe(&[process(13, 2, "Blue.exe")], &baseline, Some(13), |_| true),
            None
        );
        assert!(watch.playing());
    }
}
