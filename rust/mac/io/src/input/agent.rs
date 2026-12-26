//! Computer-use controls are unavailable without a native input backend.
use anyhow::{Result, bail};
use butterpollo_session::mcp_bridge::{DesktopRect, TextKeyEvent};
pub fn check_desktop() -> Result<()> {
    bail!("Desktop control isn't available on macOS yet")
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub monitor: DesktopRect,
    pub desktop: DesktopRect,
    pub pixels: (u32, u32),
}
impl Target {
    pub fn find(_name: &str) -> Result<Self> {
        bail!("Desktop control isn't available on macOS yet")
    }
}
pub struct Input(std::convert::Infallible);
impl Input {
    pub fn open() -> Result<Self> {
        bail!("Input injection isn't available on macOS yet")
    }
    pub fn pointer(&self, _position: (i32, i32)) -> Result<()> {
        bail!("Input injection isn't available on macOS yet")
    }
    pub fn button(&self, _button: u8, _down: bool) -> Result<()> {
        bail!("Input injection isn't available on macOS yet")
    }
    pub fn scroll(&self, _x: i32, _y: i32) -> Result<()> {
        bail!("Input injection isn't available on macOS yet")
    }
    pub fn key(&self, _event: TextKeyEvent) -> Result<()> {
        bail!("Input injection isn't available on macOS yet")
    }
}
