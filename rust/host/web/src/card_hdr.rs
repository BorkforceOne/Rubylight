//! Saves the one-click display choice for games that offer HDR only on a real HDR display
//! (`butterpollo_session::card_hdr`), for the console and the Stream Doctor alike.
use anyhow::{Context, Result};
use butterpollo_media_policy::hdr_picture::{Plan, Screen};
use butterpollo_session::{card_hdr, state::App};
use butterpollo_stream::state::Shared;
use serde_json::{Value, json};
use std::sync::{PoisonError, atomic::Ordering};

fn is(app: &App, uuid: &str) -> bool {
    app.extra.get("uuid").and_then(Value::as_str) == Some(uuid)
}

/// Changes the library's app `uuid` with `change` and saves the library, as one save in the
/// console does. The app stays its sync's: a sync writes only its own fields.
pub(crate) fn change_app<T>(
    h: &Shared,
    uuid: &str,
    change: impl FnOnce(&mut App) -> Result<T>,
) -> Result<T> {
    let mut apps = h.apps.write().unwrap_or_else(PoisonError::into_inner);
    let mut next = apps.clone();
    let app = next
        .iter_mut()
        .find(|app| is(app, uuid))
        .context("the game is no longer in the library")?;
    let result = change(app)?;
    h.assign_apps(&mut next)?;
    let mut document = h
        .app_document
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    document["apps"] = serde_json::to_value(&next)?;
    h.save_apps(&document)?;
    *apps = next;
    *h.app_document
        .write()
        .unwrap_or_else(PoisonError::into_inner) = document;
    h.config_version.fetch_add(1, Ordering::Release);
    Ok(result)
}

/// The PC's displays; none when Windows does not list them, which reads as "connect one".
pub(crate) fn screens() -> Vec<Screen> {
    butterpollo_win_display::display::screens().unwrap_or_else(|error| {
        tracing::warn!(error = %format!("{error:#}"), "the PC's HDR displays cannot be read");
        Vec::new()
    })
}

/// The library's app `uuid`.
pub(crate) fn app(h: &Shared, uuid: &str) -> Option<App> {
    let apps = h.apps.read().unwrap_or_else(PoisonError::into_inner);
    apps.iter().find(|app| is(app, uuid)).cloned()
}

/// The running game's app, `None` while another thread holds it.
pub(crate) fn running(h: &Shared) -> Option<App> {
    let id = h.try_current_app()?.as_ref().map(|app| app.id)?;
    let apps = h.apps.read().unwrap_or_else(PoisonError::into_inner);
    apps.iter().find(|app| app.id() == id).cloned()
}

/// `POST /api/apps/hdr-display` with `uuid` and `action` (`play` or `undo`): the console's one
/// click. Answers with the plan after it.
pub(crate) fn console(h: &Shared, data: &Value) -> Result<Value> {
    let text = |key: &str| data.get(key).and_then(Value::as_str).unwrap_or_default();
    let uuid = text("uuid");
    let undo = match text("action") {
        "play" => false,
        "undo" => true,
        _ => anyhow::bail!("action must be play or undo"),
    };
    let screens = screens();
    let plan = change_app(h, uuid, |app| {
        if undo {
            card_hdr::forget(app);
        } else {
            match card_hdr::plan(app, &screens).context("this game asks Windows for HDR")? {
                Plan::PlayOn(screen) => {
                    card_hdr::play_on(app, &screen);
                }
                Plan::Ready(_) => {}
                Plan::Connect => anyhow::bail!(
                    "No HDR display is connected to this PC's graphics card. Connect an HDR monitor or TV, or a dummy plug that reports HDR, then try again."
                ),
            }
        }
        Ok(card_hdr::plan(app, &screens))
    })?;
    Ok(json!({"status": true, "uuid": uuid, card_hdr::VIEW: plan.as_ref().map(card_hdr::view)}))
}
