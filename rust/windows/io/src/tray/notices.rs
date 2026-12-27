//! Balloon notifications and held-notice dispatch for the Windows tray icon.
use super::shared::{
    launch_failed,
    notifications::{NOTICES, launch_failure, show_held},
};
use anyhow::{Result, bail};
use butterpollo_session::tray::{Post, QueuedNotice, QuitGame};
use std::{mem::size_of, sync::Mutex, time::Instant};
use windows::Win32::{
    Foundation::HWND,
    UI::Shell::{NIF_INFO, NIIF_INFO, NIM_MODIFY, NOTIFYICONDATAW, Shell_NotifyIconW},
};

/// The tray icon's window while it is shown.
pub(super) static SHOWN: std::sync::Mutex<Option<isize>> = std::sync::Mutex::new(None);
/// Keeps notices in the order they reach Windows. Held across the call to Windows,
/// so never taken on the tray's window thread: a callback dispatched during that
/// call would wait for itself. [`NOTICES`] is only ever held briefly.
pub(super) static SHOWING: Mutex<()> = Mutex::new(());

/// Keep the detached stream open until the user chooses to end it. The host has its running app
/// locked while it says so, and a stream's start and the devices' requests wait for that app, so
/// this never waits for Windows to take the notification.
pub fn launch_error(app: &str, code: u32, game: Option<QuitGame>) {
    if let Some(game) = game {
        launch_failed(game);
    }
    show_held(vec![launch_failure(app, code, game)]);
}

pub(super) fn post_notice(notice: &QueuedNotice) -> Result<()> {
    let Some(window) = *SHOWN.lock().unwrap() else {
        bail!("the tray icon is not shown");
    };
    let showing = SHOWING.lock().unwrap();
    let post = NOTICES.lock().unwrap().post(notice, Instant::now());
    if post == Post::Held {
        tracing::info!(title = %notice.title, "tray notification waits for the launch error's");
        return Ok(());
    }
    let cleared = post != Post::ClearThenShow || show_notification(window, "", "");
    if cleared && show_notification(window, &notice.title, &notice.text) {
        return Ok(());
    }
    let held = NOTICES.lock().unwrap().not_shown();
    drop(showing);
    show_held(held);
    bail!("Windows did not show the notification")
}

/// Empty text takes down what is up.
fn show_notification(window: isize, title: &str, text: &str) -> bool {
    let mut icon = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: HWND(window as *mut _),
        uID: 1,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO,
        ..Default::default()
    };
    let copy = |target: &mut [u16], value: &str| {
        // Cut at a character boundary, never half a surrogate pair.
        let limit = target.len() - 1;
        let mut units = 0usize;
        let text: String = value
            .chars()
            .take_while(|c| {
                units += c.len_utf16();
                units <= limit
            })
            .collect();
        let units: Vec<u16> = text.encode_utf16().collect();
        target[..units.len()].copy_from_slice(&units);
    };
    copy(&mut icon.szInfoTitle, title);
    copy(&mut icon.szInfo, text);
    // SAFETY: icon is initialized with its exact size and terminated text buffers,
    // and Shell_NotifyIconW consumes it synchronously; hWnd is only an opaque identifier.
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &icon) }.as_bool()
}
