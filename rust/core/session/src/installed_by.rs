//! Which package manager installed this copy, so Rubylight can name the command that updates it.
//! winget and Chocolatey run setup with `--installed-by`, which setup records in HKLM; a Scoop
//! copy is an unpacked archive, known by the files Scoop keeps beside it.
//!
//! `rust/setup/src/main.rs` compiles this file standalone via `#[path]`: keep it `std`-only.

use std::path::Path;

/// The value under [`crate::host_service::KEY`] that holds the record.
pub const VALUE: &str = "InstalledBy";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageManager {
    Winget,
    Chocolatey,
    Scoop,
}
impl PackageManager {
    /// What `--installed-by` and the record may say. Scoop never runs setup.
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Winget, Self::Chocolatey]
            .into_iter()
            .find(|manager| name.trim().eq_ignore_ascii_case(manager.name()))
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Winget => "winget",
            Self::Chocolatey => "Chocolatey",
            Self::Scoop => "Scoop",
        }
    }
    pub fn update_command(self) -> &'static str {
        match self {
            Self::Winget => "winget upgrade --id RamazanKara.Rubylight --exact",
            Self::Chocolatey => "choco upgrade rubylight",
            Self::Scoop => "scoop update rubylight",
        }
    }
}

/// Whether Scoop unpacked the package in `folder`: it writes both files there.
pub fn scoop(folder: &Path) -> bool {
    folder.join("install.json").is_file() && folder.join("manifest.json").is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_names_only_what_runs_setup() {
        assert_eq!(
            PackageManager::parse("winget"),
            Some(PackageManager::Winget)
        );
        assert_eq!(
            PackageManager::parse(" chocolatey "),
            Some(PackageManager::Chocolatey)
        );
        for other in ["", "scoop", "msstore", "winget --silent"] {
            assert_eq!(PackageManager::parse(other), None, "{other}");
        }
    }

    #[test]
    fn a_scoop_copy_is_known_by_scoops_own_files() {
        let folder = tempfile::tempdir().unwrap();
        assert!(!scoop(folder.path()));
        std::fs::write(folder.path().join("manifest.json"), "{}").unwrap();
        assert!(
            !scoop(folder.path()),
            "any program can have a manifest.json"
        );
        std::fs::write(folder.path().join("install.json"), "{}").unwrap();
        assert!(scoop(folder.path()));
    }
}
