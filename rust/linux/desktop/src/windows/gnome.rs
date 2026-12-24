//! GNOME Wayland exposes window identities only through the user's Shell extension.
//! Its object lives on the Shell's existing bus connection and never starts a service.
use super::{PATIENCE, RECT, Source, Window};
use anyhow::{Context, Result};
use std::sync::{Mutex, PoisonError};
use zbus::blocking::{Connection, connection::Builder, fdo::DBusProxy};

type Row = (
    String,
    u32,
    String,
    String,
    (i32, i32, i32, i32),
    bool,
    bool,
    bool,
);

pub(super) fn read() -> Result<Vec<Window>> {
    static BUS: Mutex<Option<Connection>> = Mutex::new(None);
    let mut slot = BUS.lock().unwrap_or_else(PoisonError::into_inner);
    let bus = match slot.as_ref().filter(|bus| !bus.inner().is_closed()) {
        Some(bus) => bus,
        None => slot.insert(Builder::session()?.method_timeout(PATIENCE).build()?),
    };
    // Resolve the running Shell without activating a service.
    let shell = DBusProxy::new(bus)?.get_name_owner("org.gnome.Shell".try_into()?)?;
    let rows: Vec<Row> = bus
        .call_method(
            Some(shell.as_str()),
            "/org/rubylight/Windows",
            Some("org.rubylight.Windows"),
            "ListWindows",
            &(),
        )
        .context("the Rubylight Windows extension is unavailable in GNOME Shell")?
        .body()
        .deserialize()?;
    rows.into_iter()
        .map(window)
        .collect::<Option<_>>()
        .context("GNOME returned an incomplete window identity")
}

fn window(row: Row) -> Option<Window> {
    let (token, pid, app_id, title, (left, top, width, height), focused, fullscreen, minimized) =
        row;
    if token.len() != 16 || pid == 0 || pid > i32::MAX as u32 || width <= 0 || height <= 0 {
        return None;
    }
    let token = u64::from_str_radix(&token, 16).ok().filter(|id| *id != 0)?;
    let source = Source::Mutter(token);
    Some(Window {
        id: source.id(),
        source: Some(source),
        pid,
        app_id,
        title,
        rect: RECT {
            left,
            top,
            right: left.checked_add(width)?,
            bottom: top.checked_add(height)?,
        },
        focused: focused && !minimized,
        fullscreen,
        minimized,
    })
}
