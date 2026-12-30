//! Ownership of a fullscreen Playnite session, including a borrowed Desktop instance.
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, PartialEq, Eq)]
enum Quit {
    Leave,
    Restore,
    Close,
}

fn on_quit(borrowed: bool, shutting_down: bool, active_desktop: bool) -> Quit {
    if shutting_down {
        Quit::Leave
    } else if borrowed && active_desktop {
        Quit::Restore
    } else {
        Quit::Close
    }
}

pub(super) struct Menu {
    pub(super) program: PathBuf,
    pub(super) restore_desktop: bool,
}

impl Menu {
    pub(super) fn close(&self, timeout: Duration) {
        let action = on_quit(
            self.restore_desktop,
            butterpollo_win_io::playnite::shutting_down(),
            butterpollo_win_io::playnite::can_restore_desktop(),
        );
        if action == Quit::Leave {
            return;
        }
        let Ok(processes) = butterpollo_win_io::playnite::session_processes() else {
            return;
        };
        if action == Quit::Restore {
            if !processes
                .iter()
                .any(|p| p.name.eq_ignore_ascii_case("Playnite.DesktopApp.exe"))
                && let Err(error) = butterpollo_win_io::playnite::launch(
                    &self.program,
                    &["--startdesktop"],
                    &BTreeMap::new(),
                )
            {
                tracing::warn!(%error, "could not return Playnite to Desktop mode");
            }
            return;
        }
        let fullscreen = processes
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case("Playnite.FullscreenApp.exe"))
            .filter(|p| {
                butterpollo_win_io::process::image_path(p.pid)
                    .is_some_and(|path| Path::new(&path).parent() == self.program.parent())
            })
            .map(|p| (p.pid, p.started))
            .collect();
        butterpollo_win_io::process::stop_processes(&fullscreen, timeout);
    }
}

#[cfg(test)]
#[test]
fn quit_while_locked_closes_fullscreen_without_starting_desktop() {
    assert_eq!(on_quit(true, false, false), Quit::Close);
    assert_eq!(on_quit(true, true, true), Quit::Leave);
    assert_eq!(on_quit(true, false, true), Quit::Restore);
    assert_eq!(on_quit(false, false, true), Quit::Close);
}
