//! Text focus monitoring stays off without requesting Accessibility access.
use anyhow::{Result, bail};
use butterpollo_input_policy::text_input::{Focused, Watch};
pub enum Place {
    Unwanted,
    Unknown,
    Known,
}
pub struct FocusWatch(std::convert::Infallible);
pub fn tapped(_at: [i32; 2]) {}
impl FocusWatch {
    pub fn start_with_prepare(
        _max_text: usize,
        _touch: bool,
        _prepare: impl Fn(&mut Option<Focused>) -> Place + Send + 'static,
        _report: impl Fn(Option<Focused>) + Send + 'static,
        _failed: impl Fn(anyhow::Error) + Send + 'static,
    ) -> Result<Self> {
        bail!("Text focus monitoring isn't available on macOS yet")
    }
    pub fn set(&self, _watch: Watch) {
        match self.0 {}
    }
}
