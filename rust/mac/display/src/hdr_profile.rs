//! HDR calibration ICC profiles are Windows-only; a selected profile is refused explicitly.

use anyhow::{Result, bail};

pub struct Lease(());

impl Lease {
    pub fn acquire(_output: &str, selection: &str) -> Result<Self> {
        if selection.is_empty() {
            return Ok(Self(()));
        }
        bail!("HDR colour profiles are Windows' own; choose the device's profile \"none\" on macOS")
    }

    pub fn switch(&mut self, output: &str, selection: &str) -> Result<()> {
        *self = Self::acquire(output, selection)?;
        Ok(())
    }
}

pub fn cached_peak_luminance(_selection: &str) -> Result<Option<u32>> {
    Ok(None)
}

pub fn peak_luminance(_selection: &str) -> Result<Option<u32>> {
    Ok(None)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Calibration {
    pub display: String,
    pub profile: String,
    pub peak: u32,
}

type SessionUser = fn(
    Box<dyn FnOnce() -> Result<Option<Calibration>>>,
) -> std::io::Result<Result<Option<Calibration>>>;

/// The Windows HDR Calibration app's profile, which doesn't exist on macOS.
pub fn calibration_with(_as_session_user: SessionUser) -> Result<Option<Calibration>> {
    Ok(None)
}
