//! Two local games share one Windows display, one app lifetime and one stream.
use crate::{background::Rect, state::App, workstation::setup::validate_windows_drive_path};
use serde::{Deserialize, Serialize};

/// Nonempty so sign-in, resume, focus and quit treat a pair as a game. Never run as a command.
pub const COMMAND: &str = "rubylight:split-games";
pub const KEY: &str = "split-games";

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    pub first: String,
    pub second: String,
    pub layout: Layout,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Layout {
    SideBySide,
    TopBottom,
}

impl Layout {
    /// The second game gets the spare pixel on an odd-sized display.
    pub fn halves(self, area: Rect) -> Option<[Rect; 2]> {
        if area.width <= 0 || area.height <= 0 {
            return None;
        }
        area.x.checked_add(area.width)?;
        area.y.checked_add(area.height)?;
        let mut first = area;
        let mut second = area;
        match self {
            Self::SideBySide => {
                first.width /= 2;
                second.x += first.width;
                second.width -= first.width;
            }
            Self::TopBottom => {
                first.height /= 2;
                second.y += first.height;
                second.height -= first.height;
            }
        }
        (first.width > 0 && first.height > 0).then_some([first, second])
    }
}

impl Pair {
    pub fn validate(&self) -> Result<(), &'static str> {
        if [&self.first, &self.second]
            .into_iter()
            .any(|path| validate_windows_drive_path(std::path::Path::new(path), true).is_err())
        {
            return Err("Choose two local Windows game executables without launch options.");
        }
        if self.first.eq_ignore_ascii_case(&self.second) {
            return Err("Choose two different games for this TV.");
        }
        Ok(())
    }

    /// Reject a half-edited entry instead of treating it as a desktop or a shell command.
    pub fn from_app(app: &App) -> Result<Option<Self>, &'static str> {
        match (app.cmd.trim() == COMMAND, app.extra.get(KEY)) {
            (false, None) => Ok(None),
            (true, Some(value)) => {
                let pair: Self = serde_json::from_value(value.clone())
                    .map_err(|_| "Choose both games and a screen layout.")?;
                pair.validate()?;
                Ok(Some(pair))
            }
            _ => Err("Edit this game pair and choose both games again."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pair() -> Pair {
        Pair {
            first: r"C:\Games\Day & Night\Day.exe".into(),
            second: r"D:\Jeux\Été $5.EXE".into(),
            layout: Layout::SideBySide,
        }
    }

    #[test]
    fn only_a_complete_pair_is_a_game_pair() {
        let mut app = App::desktop();
        assert_eq!(Pair::from_app(&app), Ok(None));
        app.cmd = COMMAND.into();
        assert!(Pair::from_app(&app).is_err());
        app.extra.insert(KEY.into(), json!(pair()));
        assert_eq!(Pair::from_app(&app), Ok(Some(pair())));
        app.extra.get_mut(KEY).unwrap()["layout"] = json!("diagonal");
        assert!(Pair::from_app(&app).is_err());
        app.cmd.clear();
        assert!(Pair::from_app(&app).is_err());
    }

    #[test]
    fn refuses_commands_nonlocal_names_and_duplicate_games() {
        for first in [
            "game.exe",
            "C:game.exe",
            r"\\pc\disk\game.exe",
            r"\\?\C:\game.exe",
            r"C:\COM1.exe",
            r"C:\a\..\b.exe",
            r"C:\a.exe:other.exe",
            r"C:\game.exe -fullscreen",
            r"C:\a.bat",
            "C:/bad\nname.exe",
            r"d:\jeux\Été $5.exe",
        ] {
            assert!(
                Pair {
                    first: first.into(),
                    ..pair()
                }
                .validate()
                .is_err(),
                "{first}"
            );
        }
    }

    #[test]
    fn odd_sizes_and_negative_origins_leave_no_gap() {
        let display = Rect {
            x: -1921,
            y: -11,
            width: 1921,
            height: 1081,
        };
        let [left, right] = Layout::SideBySide.halves(display).unwrap();
        assert_eq!(
            left,
            Rect {
                width: 960,
                ..display
            }
        );
        assert_eq!(
            right,
            Rect {
                x: -961,
                width: 961,
                ..display
            }
        );
        let [top, bottom] = Layout::TopBottom.halves(display).unwrap();
        assert_eq!(
            top,
            Rect {
                height: 540,
                ..display
            }
        );
        assert_eq!(
            bottom,
            Rect {
                y: 529,
                height: 541,
                ..display
            }
        );
        assert!(
            Layout::TopBottom
                .halves(Rect {
                    height: 1,
                    ..display
                })
                .is_none()
        );
        assert!(
            Layout::SideBySide
                .halves(Rect {
                    x: i32::MAX,
                    ..display
                })
                .is_none()
        );
    }
}
