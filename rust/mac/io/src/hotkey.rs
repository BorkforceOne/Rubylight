//! Global keyboard shortcuts require native input support.
use anyhow::{Result, bail};
pub struct Hotkey(std::convert::Infallible);
impl Hotkey {
    pub fn is_alive(&self) -> bool {
        match self.0 {}
    }
    pub fn alive_flag(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        match self.0 {}
    }
    pub fn register(
        _key: u32,
        _modifiers: u32,
        _pressed: impl Fn() + Send + 'static,
    ) -> Result<Self> {
        bail!("Global hotkey registration isn't available on macOS yet")
    }
}
