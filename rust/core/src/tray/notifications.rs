//! Pairing, guest and launch notifications share one queue per tray.
//! Only the platform module posts to the desktop.
use super::super::notices::post_notice;
use anyhow::Result;
use butterpollo_session::tray::{NoticeAction, Notices, QueuedNotice, QuitGame};
use std::{sync::Mutex, time::Instant};

pub(crate) static NOTICES: Mutex<Notices> = Mutex::new(Notices::new());

fn notice(title: &str, text: &str, action: Option<NoticeAction>) -> QueuedNotice {
    QueuedNotice {
        title: title.to_owned(),
        text: text.to_owned(),
        action,
        request: None,
    }
}

/// Show a notification from the tray icon, if there is one.
pub fn notify(title: &str, text: &str) {
    let _ = post_notice(&notice(title, text, None));
}

fn request(id: &str, title: &str, text: &str, action: NoticeAction) {
    let notice = QueuedNotice {
        request: Some(id.to_owned()),
        ..notice(title, text, Some(action))
    };
    if let Err(error) = post_notice(&notice) {
        tracing::debug!(%error, ?action, "no tray notification for a request");
    }
}

/// Clicking the notification opens the console at the PIN.
pub fn notify_pairing(id: &str, title: &str, text: &str) {
    request(id, title, text, NoticeAction::EnterPin);
}
/// Clicking the notification opens the console.
pub fn notify_guest_join(id: &str, title: &str, text: &str) {
    request(id, title, text, NoticeAction::GuestJoin);
}

/// Discard a pending notice when its pairing or guest request ends.
pub fn request_ended(id: &str) {
    NOTICES.lock().unwrap().request_ended(id);
}

/// Called from the host's loop: a launch error nobody answered lets others go up.
pub fn release_overdue_notices() {
    let held = NOTICES.lock().unwrap().tick(Instant::now());
    show_held(held);
}

/// When [`release_overdue_notices`] next has something to release.
pub fn notices_due() -> Option<Instant> {
    NOTICES.lock().unwrap().due()
}

/// Show a notification from the tray icon, or say why it could not be shown.
pub fn try_notify(title: &str, text: &str) -> Result<()> {
    post_notice(&notice(title, text, None))
}

/// What happened, then what to do: the stream stays open until the user ends it.
/// Clicking quits only while the notice is fresh (the session tray model
/// stops honoring it after 30 s), so the text sends the user to the tray
/// menu instead of promising a click that may no longer quit.
pub(crate) fn launch_error_notice(app: &str, code: u32) -> butterpollo_session::tray::Notice {
    (
        "Launch failed",
        format!(
            "{app} closed right after it started (exit code {}). Open the tray menu to end the stream.",
            code as i32
        ),
    )
}

pub(crate) fn launch_failure(app: &str, code: u32, game: Option<QuitGame>) -> QueuedNotice {
    let (title, text) = launch_error_notice(app, code);
    notice(title, &text, game.map(NoticeAction::QuitApp))
}

/// Put up a launch error, or notices that waited for its notification to go, on a
/// thread of their own: callers include the window procedure and the host's loop.
pub(crate) fn show_held(held: Vec<QueuedNotice>) {
    if held.is_empty() {
        return;
    }
    let shown = std::thread::Builder::new()
        .name("tray-notices".into())
        .spawn(move || {
            for notice in &held {
                if let Err(error) = post_notice(notice) {
                    tracing::warn!(%error, title = %notice.title, "a tray notification was not shown");
                }
            }
        });
    if let Err(error) = shown {
        tracing::warn!(%error, "no thread for held tray notifications");
    }
}
