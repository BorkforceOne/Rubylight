//! The host display diagnostic requires the Windows virtual display driver.

use anyhow::{Result, bail};
use std::path::Path;

pub fn run(_report: &Path) -> Result<bool> {
    bail!("The host display diagnostic is unavailable on macOS")
}
