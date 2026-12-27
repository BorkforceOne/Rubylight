//! iPhone and iPad launcher integration. No PC address, credentials or game name crosses
//! into WidgetKit or the Live Activity. A widget link only asks for a local page.

use std::time::{Duration, Instant};

use crate::console;
use crate::ui::Screen;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Destination {
    Continue,
    Games,
    Pcs,
}

impl Destination {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "rubylight://nightjar/continue" => Some(Self::Continue),
            "rubylight://nightjar/games" => Some(Self::Games),
            "rubylight://nightjar/pcs" => Some(Self::Pcs),
            _ => None,
        }
    }

    pub(crate) fn page(
        self,
        sources: &[console::Source<'_>],
        recents: &[crate::config::Recent],
        hidden: &[crate::config::Favourite],
        root: Screen,
    ) -> Screen {
        match self {
            Self::Pcs => Screen::Hosts,
            Self::Games if console::has_library(sources) => Screen::AllGames,
            Self::Games => root,
            // A game still running on a PC belongs here too, so exclude only hidden games.
            Self::Continue => console::recently_shown(sources, recents, &[], hidden, 1)
                .first()
                .map_or(root, |game| Screen::Game {
                    host: game.host,
                    app: game.app_id,
                }),
        }
    }
}

/// Take precedence over a pending automatic start at URL delivery. Waiting for the launcher
/// to be ready first would let its countdown finish. The inbox still waits for the PIN.
pub(crate) fn take_widget_link(
    text: &str,
    playing: bool,
    links: &crate::link_channel::Inbox,
    play: &mut crate::open_play::OpenPlay,
    dialog: &mut crate::ui::Dialog,
) -> bool {
    if Destination::parse(text).is_none() {
        return false;
    }
    // The widget already brought a live stream forward. Leave its return page alone.
    if !playing {
        play.cancel_unarmed(dialog);
        links.put(text.to_owned());
    }
    true
}

/// Auto tracks Dynamic Type in UIKit points. Leave room for the narrow launcher layout and
/// landscape controls. Explicit Interface size still wins in Launcher::zoom_now.
fn text_scale(body: f32, width: f32, height: f32) -> Option<u32> {
    if ![body, width, height]
        .iter()
        .all(|n| n.is_finite() && *n > 0.0)
    {
        return None;
    }
    let fits = (width / 290.0).min(height / 260.0).clamp(1.0, 1.8);
    Some(((body / 17.0).clamp(0.85, fits) * 100.0).round() as u32)
}

/// Values shared with StreamAttributes.ContentState in Activity.swift.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
enum Status {
    Idle = 0,
    Playing = 1,
    Reconnecting = 2,
    Background = 3,
}

#[derive(Default)]
pub(crate) struct Phone {
    last: Option<(Status, Instant)>,
    pub(crate) in_stream: bool,
}

impl Phone {
    /// Refresh the three-minute stale date sparingly while running. Neither a connection
    /// attempt nor a background callback starts an activity. The first idle clears orphans.
    fn report(&mut self, status: Status, private: bool, now: Instant) -> Option<Status> {
        self.in_stream = status != Status::Idle;
        let status = if private { Status::Idle } else { status };
        if let Some((last, sent)) = self.last
            && last == status
            && (matches!(last, Status::Idle | Status::Background)
                || now.duration_since(sent) < Duration::from_secs(60))
        {
            return None;
        }
        self.last = Some((status, now));
        Some(status)
    }
}

#[cfg(target_os = "ios")]
impl crate::App {
    fn phone_status(&mut self, state: Status) {
        let private = self.launcher.pin.as_ref().is_some_and(|pin| pin.lock_on());
        if let Some(change) = self.iphone.report(state, private, Instant::now()) {
            crate::ios_bridge::launcher::stream_activity(change as i32);
        }
    }

    pub(crate) fn phone_away(&mut self, quitting: bool) {
        crate::ios_bridge::launcher::detach();
        self.phone_status(if !quitting && self.iphone.in_stream {
            Status::Background
        } else {
            Status::Idle
        });
    }

    pub(crate) fn phone_step(&mut self) {
        use crate::ios_bridge::launcher;
        use crate::ui::Dialog;

        let status = match self.streaming.as_ref() {
            Some((stream, _)) if stream.network_lost => Status::Reconnecting,
            Some(_) => Status::Playing,
            None if self
                .attempts
                .current()
                .is_some_and(|c| c.plan().reconnecting) =>
            {
                Status::Reconnecting
            }
            None => Status::Idle,
        };
        if status != Status::Idle {
            if !self.iphone.in_stream {
                launcher::detach();
            }
            self.phone_status(status);
            return;
        }
        self.phone_status(status);
        let ready = !self.launch_pending() && !self.launcher.locked();
        let back = ready
            && self.launcher.screen != self.launcher.root()
            && matches!(self.launcher.dialog, Dialog::None)
            && !self.launcher.controllers_captured()
            && !self.gui.ctx.text_edit_focused();
        let menu = ready
            && matches!(self.launcher.dialog, Dialog::GameMenu { .. })
            && self.launcher.uses_touch_menus();
        let view = launcher::update(self.window, back, menu);
        if view.went_back && back {
            self.gui.queue_launcher_nav(egui::Key::Escape);
            self.gui.ctx.request_repaint();
        }
        let scale = text_scale(view.body, view.width, view.height);
        if scale != self.launcher.auto_zoom {
            self.launcher.auto_zoom = scale;
            self.gui.ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fixed_widget_pages_open_and_an_empty_library_falls_back_to_home() {
        for (path, destination) in [
            ("continue", Destination::Continue),
            ("games", Destination::Games),
            ("pcs", Destination::Pcs),
        ] {
            let link = format!("rubylight://nightjar/{path}");
            assert_eq!(Destination::parse(&link), Some(destination));
            for extra in ["/launch", "?play=1", "#fragment", " "] {
                assert_eq!(Destination::parse(&format!("{link}{extra}")), None);
            }
            let page = destination.page(&[], &[], &[], Screen::Home);
            assert_eq!(
                page,
                if path == "pcs" {
                    Screen::Hosts
                } else {
                    Screen::Home
                }
            );
        }
        assert_eq!(Destination::parse("rubylight://play/continue"), None);
    }

    #[test]
    fn continue_checks_pairing_and_skips_hidden_games() {
        use crate::config::{Favourite, HostRecord, Recent};
        use nightjar_policy::console::{ClassicApp, ClassicApps, classic_library};
        use std::sync::Arc;

        let record = HostRecord {
            unique_id: "pc".into(),
            server_certificate: Some("paired".into()),
            ..Default::default()
        };
        let mut hosts = crate::hosts::Hosts::without_discovery(vec![record], Arc::new(|| {}));
        let host = &mut hosts.list[0];
        let apps = ClassicApps {
            apps: [7, 9]
                .map(|id| ClassicApp {
                    id,
                    name: format!("Game {id}"),
                    uuid: id.to_string(),
                    art_version: String::new(),
                })
                .to_vec(),
            ..Default::default()
        };
        host.classic = Some(Arc::new(classic_library(&apps, None)));
        let recent = [7, 9].map(|id| Recent {
            host: "pc".into(),
            install_id: id.to_string(),
            app_id: id,
            title: format!("Game {id}"),
            at: 100 - u64::from(id),
        });
        let hidden = [Favourite {
            host: "pc".into(),
            install_id: "7".into(),
            app_id: 7,
            title: "Game 7".into(),
        }];
        let page = |host: &crate::hosts::Host| {
            let view = host.ui_view();
            let sources = [console::Source::of(&view)];
            Destination::Continue.page(&sources, &recent, &hidden, Screen::Hosts)
        };
        assert_eq!(
            page(host),
            Screen::Game {
                host: host.id,
                app: 9
            }
        );
        host.record.server_certificate = None;
        assert_eq!(page(host), Screen::Hosts);
    }

    #[test]
    fn dynamic_type_tracks_the_system_and_fits_the_current_orientation() {
        assert_eq!(text_scale(17.0, 393.0, 852.0), Some(100));
        assert_eq!(text_scale(15.0, 393.0, 852.0), Some(88));
        assert_eq!(text_scale(20.0, 393.0, 852.0), Some(118));
        assert_eq!(text_scale(42.0, 320.0, 568.0), Some(110));
        assert_eq!(text_scale(42.0, 568.0, 320.0), Some(123));
        assert_eq!(text_scale(42.0, 1024.0, 768.0), Some(180));
        assert_eq!(text_scale(0.0, 0.0, 0.0), None);
    }

    #[test]
    fn activity_follows_one_stream_and_ends_on_leave_or_pin_lock() {
        use Status::*;
        let mut phone = Phone::default();
        let start = Instant::now();
        assert_eq!(phone.report(Idle, false, start), Some(Idle));
        assert_eq!(phone.report(Idle, false, start), None);
        assert_eq!(phone.report(Playing, false, start), Some(Playing));
        assert_eq!(phone.report(Playing, false, start), None);
        let later = start + Duration::from_secs(60);
        assert_eq!(phone.report(Playing, false, later), Some(Playing));
        for change in [Reconnecting, Playing, Background, Playing, Idle] {
            assert_eq!(phone.report(change, false, later), Some(change));
        }
        assert!(!phone.in_stream);
        assert_eq!(phone.report(Playing, true, later), None);
        assert!(phone.in_stream);
        assert_eq!(phone.report(Playing, false, later), Some(Playing));
        assert_eq!(phone.report(Playing, true, later), Some(Idle));
    }
}
