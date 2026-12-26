//! An opted-in user service can outlive a login and inherit its display names.
//! This process stays private-only even when a login appears. Only a new host,
//! with that login's environment and active-seat watch, gets desktop access.
use super::SessionSignals;
use anyhow::Result;
use std::{
    os::unix::process::CommandExt,
    process::Command,
    sync::atomic::{AtomicU8, Ordering},
};
use zbus::{blocking::Proxy, zvariant::OwnedObjectPath};

pub(crate) const GAMEPAD_WARNING: &str = "Controllers need an active local login. Use Gamescope’s keyboard and mouse controls until you sign in at the PC and end this game.";

const NORMAL: u8 = 0;
const PRIVATE: u8 = 1;
const DESKTOP: u8 = 2;
static MODE: AtomicU8 = AtomicU8::new(NORMAL);

fn has_display<'a>(mut environment: impl Iterator<Item = (&'a str, &'a str)>) -> bool {
    environment
        .any(|(key, value)| matches!(key, "DISPLAY" | "WAYLAND_DISPLAY") && !value.is_empty())
}

fn mode(boot: bool, display: bool, local: impl FnOnce() -> bool) -> u8 {
    if !boot {
        NORMAL
    } else if display && local() {
        DESKTOP
    } else {
        PRIVATE
    }
}

/// Called by the systemd user service before the runtime, tray, or host starts.
/// A normal desktop or standalone compositor does not opt in to this policy.
pub fn initialize() -> Result<()> {
    let output = Command::new("/usr/bin/systemctl")
        .args([
            "--user",
            "show",
            "--property=ActiveState",
            "--value",
            "rubylight-boot.target",
        ])
        .output()?;
    if !output.status.success() {
        anyhow::bail!(
            "systemctl: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let boot = matches!(
        output.stdout.trim_ascii(),
        b"active" | b"activating" | b"reloading"
    );
    // A lingering user manager can retain the previous login's ID. Use
    // logind's "auto" for the first check, readiness and the seat watcher.
    if boot && std::env::var_os("XDG_SESSION_ID").is_some() {
        return Err(Command::new(std::env::current_exe()?)
            .args(std::env::args_os().skip(1))
            .env_remove("XDG_SESSION_ID")
            .exec()
            .into());
    }
    let display = ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty()));
    let chosen = mode(boot, display, || local_login().unwrap_or(false));
    if chosen == PRIVATE {
        // The user manager can retain the previous login's environment. Remove
        // it from this process and its children without changing the manager or
        // mutating a multithreaded process environment after opening D-Bus.
        let mut host = Command::new(std::env::current_exe()?);
        host.args(std::env::args_os().skip(1));
        for key in [
            "DISPLAY",
            "WAYLAND_DISPLAY",
            "XAUTHORITY",
            "XDG_CURRENT_DESKTOP",
            "XDG_SESSION_TYPE",
            "GAMESCOPE_WAYLAND_DISPLAY",
            "SWAYSOCK",
            "HYPRLAND_INSTANCE_SIGNATURE",
        ] {
            if std::env::var_os(key).is_some() {
                host.env_remove(key);
            }
        }
        if host.get_envs().next().is_some() {
            return Err(host.exec().into());
        }
    }
    MODE.store(chosen, Ordering::Release);
    Ok(())
}

pub fn private_only() -> bool {
    MODE.load(Ordering::Acquire) == PRIVATE
}

pub fn needs_seat() -> bool {
    MODE.load(Ordering::Acquire) == DESKTOP
}

pub fn require_desktop() -> Result<()> {
    anyhow::ensure!(
        !private_only() && (!needs_seat() || super::is_console_session_for_virtual_hid_quiet()),
        "Sign in at the PC first. Before sign-in only private Gamescope games are available."
    );
    Ok(())
}

/// Never adopt another user's desktop, an SSH login or a display name from a client.
fn local_login() -> Result<bool> {
    let session = SessionSignals::login()?;
    let (seat, _): (String, OwnedObjectPath) = session.proxy.get_property("Seat")?;
    Ok(seat == "seat0"
        && !session.proxy.get_property::<bool>("Remote")?
        && session.proxy.get_property::<bool>("Active")?)
}

/// Check the user manager too. Restarting before it imports the environment loops.
pub fn desktop_ready() -> Result<bool> {
    if !local_login()? {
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

#[test]
fn boot_service_needs_a_display_and_a_verified_login_even_after_logout() {
    assert_eq!(mode(true, true, || false), PRIVATE);
    assert_eq!(mode(true, false, || true), PRIVATE);
    assert_eq!(mode(true, true, || true), DESKTOP);
    assert_eq!(mode(false, true, || panic!("ordinary compositor")), NORMAL);
    assert_eq!(mode(false, false, || panic!("ordinary service")), NORMAL);
}
