//! Desktop notifications in place of Windows' balloons, with the same held-notice policy.
use super::Action;
use super::shared::{
    launch_failed,
    notifications::{NOTICES, launch_failure, show_held},
};
use anyhow::{Context, Result};
use butterpollo_session::tray::{NoticeAction, Post, QueuedNotice, QuitGame};
use std::{
    collections::HashMap,
    sync::{Mutex, Once, PoisonError, mpsc},
    time::Instant,
};
use zbus::{blocking::Connection, zvariant::Value};

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

/// Keeps notices in the order they reach the desktop. [`NOTICES`] is only ever held briefly.
static SHOWING: Mutex<()> = Mutex::new(());
/// The notification that is up, and the questions waiting for an answer.
static UP: Mutex<Option<u32>> = Mutex::new(None);
static QUESTIONS: Mutex<Vec<(u32, Action, mpsc::Sender<Action>)>> = Mutex::new(vec![]);

/// Keep the detached stream open until the user chooses to end it.
pub fn launch_error(app: &str, code: u32, game: Option<QuitGame>) {
    if let Some(game) = game {
        launch_failed(game);
    }
    if let Err(error) = post_notice(&launch_failure(app, code, game)) {
        tracing::warn!(%error, "no notification for a launch error");
    }
}
/// Never activate a desktop shell from a pairing request. On headless systems
/// activation may wait for a whole login while a client waits for its PIN.
fn notification_bus() -> Result<Connection> {
    let bus = super::ITEM
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .context("the tray icon is not shown")?;
    anyhow::ensure!(
        crate::dbus::running(&bus, SERVICE),
        "no notification service is running"
    );
    Ok(bus)
}

pub(super) fn post_notice(notice: &QueuedNotice) -> Result<()> {
    let bus = notification_bus()?;
    listen(&bus);
    let showing = SHOWING.lock().unwrap_or_else(PoisonError::into_inner);
    let post = NOTICES.lock().unwrap().post(notice, Instant::now());
    if post == Post::Held {
        tracing::info!(title = %notice.title, "notification waits for the launch error's");
        return Ok(());
    }
    let actions: &[&str] = match notice.action {
        Some(NoticeAction::EnterPin) => &["default", "Enter PIN", "open", "Enter PIN"],
        Some(NoticeAction::GuestJoin) => &["default", "Open", "open", "Open"],
        Some(NoticeAction::QuitApp(_)) => &["default", "End the stream", "open", "End the stream"],
        None => &[],
    };
    // One notification at a time, as the tray balloon is: a new one takes the old one's place.
    let replaced = UP.lock().unwrap().unwrap_or(0);
    match show(&bus, replaced, &notice.title, &notice.text, actions, 1) {
        Ok(id) => {
            *UP.lock().unwrap() = Some(id);
            Ok(())
        }
        Err(error) => {
            let held = NOTICES.lock().unwrap().not_shown();
            drop(showing);
            show_held(held);
            Err(error)
        }
    }
}
fn show(
    bus: &Connection,
    replaces: u32,
    title: &str,
    text: &str,
    actions: &[&str],
    urgency: u8,
) -> Result<u32> {
    let mut hints: HashMap<&str, Value> = HashMap::new();
    hints.insert("urgency", Value::from(urgency));
    hints.insert("desktop-entry", Value::from("rubylight"));
    // Device and app names reach the text, and the body may be read as markup.
    let text = text
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let reply = bus
        .call_method(
            Some(SERVICE),
            PATH,
            Some(SERVICE),
            "Notify",
            &(
                "Rubylight",
                replaces,
                "rubylight",
                title,
                text.as_str(),
                actions,
                hints,
                -1i32,
            ),
        )
        .context("the desktop did not show the notification")?;
    Ok(reply.body().deserialize::<u32>()?)
}
/// Listens for clicks and closed notifications, once.
fn listen(bus: &Connection) {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let bus = bus.clone();
        let spawned = std::thread::Builder::new()
            .name("notifications".into())
            .spawn(move || {
                if let Err(error) = answers(&bus) {
                    tracing::debug!(%error, "notification clicks are not heard");
                }
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "no thread for notification clicks");
        }
    });
}
fn answers(bus: &Connection) -> Result<()> {
    let proxy = zbus::blocking::Proxy::new(bus, SERVICE, PATH, SERVICE)?;
    for message in proxy.receive_all_signals()? {
        let header = message.header();
        let member = header.member().map(|m| m.as_str().to_owned());
        match member.as_deref() {
            Some("ActionInvoked") => {
                let (id, key): (u32, String) = message.body().deserialize()?;
                invoked(id, &key);
            }
            Some("NotificationClosed") => {
                let (id, _reason): (u32, u32) = message.body().deserialize()?;
                QUESTIONS.lock().unwrap().retain(|(up, ..)| *up != id);
                let mut up = UP.lock().unwrap();
                if *up == Some(id) {
                    *up = None;
                    drop(up);
                    let held = NOTICES.lock().unwrap().timed_out(Instant::now());
                    show_held(held);
                }
            }
            _ => {}
        }
    }
    Ok(())
}
fn invoked(id: u32, key: &str) {
    let question = {
        let mut questions = QUESTIONS.lock().unwrap();
        let at = questions.iter().position(|(up, ..)| *up == id);
        at.map(|at| questions.remove(at))
    };
    if let Some((_, action, sender)) = question {
        // Only the button named for the action confirms; a click on the text does not.
        if key == "confirm" {
            let _ = sender.send(action);
        }
        return;
    }
    if *UP.lock().unwrap() != Some(id) {
        return;
    }
    let (action, held) = NOTICES.lock().unwrap().clicked(Instant::now());
    show_held(held);
    let action = match action {
        Some(NoticeAction::EnterPin) => Action::EnterPin,
        Some(NoticeAction::GuestJoin) => Action::Open,
        Some(NoticeAction::QuitApp(game)) => Action::QuitApp(Some(game)),
        None => return,
    };
    if let Some(sender) = super::ACTIONS.lock().unwrap().as_ref() {
        let _ = sender.send(action);
    }
}
/// Sends `action`, after asking in a notification when it ends something. Without a notification
/// service it is sent at once: the user picked it from the menu.
pub(super) fn confirm_then(action: Action, sender: &mpsc::Sender<Action>) {
    let (text, button) = match action {
        Action::StopSessions => (
            "Stop all streams and restore the displays?".to_owned(),
            "Stop streams",
        ),
        Action::QuitApp(game) => {
            let Some(text) = super::app().quit_question(game) else {
                return;
            };
            (text, "Quit app")
        }
        Action::Restart => (
            "Restart Rubylight? Running streams will end.".to_owned(),
            "Restart",
        ),
        Action::Quit => (
            "Quit Rubylight? Running streams will end.".to_owned(),
            "Quit",
        ),
        _ => {
            let _ = sender.send(action);
            return;
        }
    };
    let sender = sender.clone();
    // The menu's caller waits for the D-Bus reply, so the question is asked elsewhere.
    let asked = std::thread::Builder::new()
        .name("tray-confirm".into())
        .spawn(move || {
            let shown = notification_bus().and_then(|bus| {
                listen(&bus);
                let actions = ["confirm", button, "cancel", "Cancel"];
                show(&bus, 0, "Rubylight", &text, &actions, 2)
            });
            match shown {
                Ok(id) => QUESTIONS.lock().unwrap().push((id, action, sender)),
                Err(_) => {
                    let _ = sender.send(action);
                }
            }
        });
    if let Err(error) = asked {
        tracing::warn!(%error, "the tray action could not be confirmed");
    }
}
