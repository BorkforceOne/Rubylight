//! Privacy curtain isn't available on macOS yet.

use anyhow::{Result, bail};
use butterpollo_config::config::PrivacyCurtainMode;

#[derive(Clone)]
pub struct PosterBitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

pub struct CurtainSpec {
    pub mode: PrivacyCurtainMode,
    pub captured_output: Option<String>,
    pub poster: Option<PosterBitmap>,
}

pub struct CurtainHandle(std::convert::Infallible);
// Its owner ends it by dropping it, as on the other systems.
impl Drop for CurtainHandle {
    fn drop(&mut self) {
        match self.0 {}
    }
}

impl CurtainHandle {
    pub fn monitors_covered(&self) -> u32 {
        match self.0 {}
    }

    pub fn dismiss_signal(&self) -> Option<impl Fn() + Send + 'static> {
        match self.0 {}
        #[allow(unreachable_code)]
        Option::<fn()>::None
    }

    pub fn show(_spec: CurtainSpec, _on_emergency: impl Fn() + Send + 'static) -> Result<Self> {
        bail!("Privacy curtain isn't available on macOS yet")
    }
}
