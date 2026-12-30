//! The console runs independently of desktop notifications and menu-bar controls.
use anyhow::{Result, bail};
pub use butterpollo_session::tray::{Action, status};
use butterpollo_session::tray::{Icon, QuitGame};
pub use status::WorkStatus;
use std::{path::PathBuf, sync::mpsc, time::Instant};
pub const PAGE_ENTER_PIN: &str = "/devices?pair=pin";
pub const PAGE_PAIR_QR: &str = "/devices?pair=qr";
pub const PAGE_BACKUP: &str = "/troubleshoot#backup";
pub const PAGE_HOME: &str = "/";
pub const PAGE_UPDATES: &str = "/settings/pc#updates";
pub fn notify(_title: &str, _text: &str) {}
pub fn notify_pairing(_request: &str, _title: &str, _text: &str) {}
pub fn pairing_request_ended(_request: &str) {}
pub fn notify_guest_join(_request: &str, _title: &str, _text: &str) {}
pub fn guest_join_ended(_request: &str) {}
pub fn release_overdue_notices() {}
pub fn notices_due() -> Option<Instant> {
    None
}
pub fn try_notify(_title: &str, _text: &str) -> Result<()> {
    bail!("Desktop notification delivery isn't available on macOS yet")
}
pub fn launch_error(_app: &str, _code: u32, _game: Option<QuitGame>) {}
pub fn show_app(_icon: Icon, _app: Option<(&str, QuitGame)>, _summary: Option<&str>) {}
pub fn show_workstation(_work: Option<WorkStatus>) {}
pub fn show_update(_version: Option<&str>) {}
pub fn show_problem(_problem: Option<&str>) {}
pub fn set_live_bitrate(_bitrate: Option<status::LiveBitrate>) {}

pub struct Tray(std::convert::Infallible);
// Its owner ends it by dropping it, as on the other systems.
impl Drop for Tray {
    fn drop(&mut self) {
        match self.0 {}
    }
}
impl Tray {
    pub fn new(_icon: PathBuf, _port: u16) -> Result<(Self, mpsc::Receiver<Action>)> {
        bail!("Menu bar integration isn't available on macOS yet")
    }
    pub fn new_options(
        _icon: PathBuf,
        _port: u16,
        _hide_controls: bool,
    ) -> Result<(Self, mpsc::Receiver<Action>)> {
        bail!("Menu bar integration isn't available on macOS yet")
    }
}
pub fn open_web(_port: u16) -> Result<()> {
    bail!("Opening the console from the menu bar isn't available on macOS yet")
}
pub fn open_web_page(_port: u16, _page: &str) -> Result<()> {
    bail!("Opening the console from the menu bar isn't available on macOS yet")
}
