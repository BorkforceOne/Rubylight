//! A systemd user service started before its desktop has no display environment.
//! This process stays private-only even when a login appears. Only a new host,
//! with that login's environment and active-seat watch, gets desktop access.
use super::SessionSignals;
use anyhow::Result;
use std::sync::atomic::{AtomicBool, Ordering};
use zbus::{blocking::Proxy, zvariant::OwnedObjectPath};

pub(crate) const GAMEPAD_WARNING: &str = "Controllers need an active local login. Use Gamescope’s keyboard and mouse controls until you sign in at the PC and end this game.";

static PRIVATE_ONLY: AtomicBool = AtomicBool::new(false);

fn has_display<'a>(mut environment: impl Iterator<Item = (&'a str, &'a str)>) -> bool {
    environment
        .any(|(key, value)| matches!(key, "DISPLAY" | "WAYLAND_DISPLAY") && !value.is_empty())
}

/// Called once by the supervised host before accepting connections.
pub fn before_login() -> bool {
    let private = ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .all(|key| std::env::var_os(key).is_none_or(|value| value.is_empty()));
    PRIVATE_ONLY.store(private, Ordering::Release);
    private
}

pub fn private_only() -> bool {
    PRIVATE_ONLY.load(Ordering::Acquire)
}

pub fn require_desktop() -> Result<()> {
    anyhow::ensure!(
        !private_only(),
        "Sign in at the PC first. Before sign-in only private Gamescope games are available."
    );
    Ok(())
}

/// Never adopt another user's desktop, an SSH login or a display name from a client.
/// Check the user manager too. Restarting before it imports the environment loops.
pub fn desktop_ready() -> Result<bool> {
    let session = SessionSignals::login()?;
    let (seat, _): (String, OwnedObjectPath) = session.proxy.get_property("Seat")?;
    if seat != "seat0"
        || session.proxy.get_property::<bool>("Remote")?
        || !session.proxy.get_property::<bool>("Active")?
    {
        return Ok(false);
    }
    let bus = crate::dbus::session()?;
    let manager = Proxy::new(
        &bus,
        "org.freedesktop.systemd1",
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
    )?;
    let environment: Vec<String> = manager.get_property("Environment")?;
    Ok(has_display(
        environment.iter().filter_map(|entry| entry.split_once('=')),
    ))
}

#[test]
fn boot_service_waits_for_a_real_display_variable() {
    assert!(!has_display(
        [
            ("DISPLAY", ""),
            ("XDG_SESSION_TYPE", "wayland"),
            ("MY_DISPLAY", ":1")
        ]
        .into_iter()
    ));
    for display in [("DISPLAY", ":1"), ("WAYLAND_DISPLAY", "wayland-0")] {
        assert!(has_display([display].into_iter()));
    }
}
