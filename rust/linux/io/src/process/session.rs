//! The user, account and login session the host streams.
use anyhow::Result;
use std::os::unix::fs::MetadataExt;

mod user;
pub use user::*;

const SYSTEM: &str = "Linux";

/// `auto` also finds a graphical login for a service started by the user's systemd manager,
/// whose process need not belong to that login's scope.
pub(crate) fn login_session() -> Result<zbus::blocking::Proxy<'static>> {
    login_session_on(&crate::dbus::system()?, "org.freedesktop.login1")
}
pub(super) fn login_session_on(
    bus: &zbus::blocking::Connection,
    owner: &str,
) -> Result<zbus::blocking::Proxy<'static>> {
    Ok(zbus::blocking::Proxy::new(
        bus,
        owner.to_owned(),
        login_path(bus, owner)?,
        "org.freedesktop.login1.Session",
    )?)
}
pub(super) fn login_path(
    bus: &zbus::blocking::Connection,
    owner: &str,
) -> Result<zbus::zvariant::OwnedObjectPath> {
    let name = std::env::var("XDG_SESSION_ID").unwrap_or_else(|_| "auto".into());
    Ok(bus
        .call_method(
            Some(owner),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "GetSession",
            &(name,),
        )?
        .body()
        .deserialize()?)
}
pub(super) const SAVER: &str = "org.freedesktop.ScreenSaver";
pub(super) const SAVER_PATH: &str = "/org/freedesktop/ScreenSaver";
pub fn session_locked() -> Result<bool> {
    let login = || -> Result<bool> { Ok(login_session()?.get_property("LockedHint")?) };
    login().or_else(|_| {
        Ok(crate::dbus::session()?
            .call_method(Some(SAVER), SAVER_PATH, Some(SAVER), "GetActive", &())?
            .body()
            .deserialize()?)
    })
}
/// [`current_session`] for a process of this user, 0 for any other user's.
pub fn process_session(pid: u32) -> Result<u32> {
    let owner = std::fs::metadata(format!("/proc/{pid}"))?.uid();
    Ok(if owner == uid() { SESSION } else { 0 })
}
pub fn ensure_streaming_session() -> Result<()> {
    anyhow::ensure!(
        !super::console_moved_on(),
        "the host's graphical login is no longer active"
    );
    Ok(())
}
