//! Persist the optional shared USB/IP driver choice across setup and updates.
use anyhow::{Context, Result};
use std::path::Path;

const CHOICE: &str = "usbip-driver.json";

pub fn selected(profile: &Path, explicit: Option<bool>) -> bool {
    explicit.or_else(|| remembered(profile)).unwrap_or(false)
}

/// The answer an earlier run saved; `None` when there is none to read.
pub fn remembered(profile: &Path) -> Option<bool> {
    remembered_choice(profile, CHOICE)
}

pub(crate) fn remembered_choice(profile: &Path, file: &str) -> Option<bool> {
    let bytes = std::fs::read(profile.join(file)).ok()?;
    let choice: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    choice["enabled"].as_bool()
}

pub fn remember(profile: &Path, enabled: bool) -> Result<()> {
    remember_choice(
        profile,
        CHOICE,
        enabled,
        "saving the USB audio and haptics installer choice",
    )
}

/// Save `answer`. `None` when nobody was asked, as in a quiet run without the option: an earlier
/// answer stays, and without one the installer still asks.
pub fn remember_answer(profile: &Path, answer: Option<bool>) -> Result<()> {
    answer.map_or(Ok(()), |enabled| remember(profile, enabled))
}

pub(crate) fn remember_choice(
    profile: &Path,
    file: &str,
    enabled: bool,
    context: &str,
) -> Result<()> {
    use anyhow::bail;
    std::fs::create_dir_all(profile)?;
    let target = profile.join(file);
    let temp = profile.join(format!("{file}.tmp-{}", std::process::id()));
    let bytes = if enabled {
        br#"{"enabled":true}"#.as_slice()
    } else {
        br#"{"enabled":false}"#.as_slice()
    };
    if let Err(error) = std::fs::write(&temp, bytes) {
        let _ = std::fs::remove_file(&temp);
        return Err(error).context(context.to_owned());
    }
    if let Err(error) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_file(&temp);
        bail!("{context}: {error}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usbip_stays_optional_and_updates_keep_the_explicit_choice() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let profile = temp.path();
        assert!(!selected(profile, None));
        assert!(selected(profile, Some(true)));
        // An update nobody was asked in leaves the question open.
        remember_answer(profile, None)?;
        assert_eq!(remembered(profile), None);
        remember_answer(profile, Some(true))?;
        remember_answer(profile, None)?;
        assert_eq!(remembered(profile), Some(true));
        assert!(selected(profile, None));
        assert!(!selected(profile, Some(false)));
        remember(profile, false)?;
        assert!(!selected(profile, None));
        std::fs::write(profile.join(CHOICE), b"interrupted write")?;
        assert!(!selected(profile, None));
        Ok(())
    }
}
