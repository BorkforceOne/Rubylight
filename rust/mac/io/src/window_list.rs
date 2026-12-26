//! The host does not enumerate windows or request Screen Recording access.
use butterpollo_session::audio_scope::DisplayWindow;
pub struct TopWindow {
    pub pid: u32,
    pub title: String,
    pub foreground: bool,
    pub minimized: bool,
    pub owned: bool,
    pub tool: bool,
    pub cloaked: bool,
}
pub fn visible() -> Vec<TopWindow> {
    Vec::new()
}
pub fn audio_windows() -> anyhow::Result<Vec<DisplayWindow>> {
    anyhow::bail!("Window enumeration isn't available on macOS yet")
}
