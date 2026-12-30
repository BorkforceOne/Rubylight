//! The Vulkan HDR layer is part of the Windows host only.

use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub fn manifest() -> Result<PathBuf> {
    bail!("the Vulkan HDR layer is part of the Windows host")
}

pub fn installed(_path: &Path) -> bool {
    false
}

pub fn register(enabled: bool) -> Result<()> {
    if enabled {
        bail!("the Vulkan HDR layer is part of the Windows host");
    }
    Ok(())
}

pub fn reconcile(_enabled: bool) -> Result<()> {
    Ok(())
}

pub fn status(enabled: bool) -> Value {
    json!({
        "status": true,
        "installed": false,
        "enabled": enabled,
        "available": false,
        "manifest": "",
        "active": false,
    })
}

pub struct Lease;

impl Lease {
    pub fn acquire() -> Result<Self> {
        Ok(Self)
    }
}
