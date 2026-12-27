//! A persistent home only for the Steam inside Gamescope. No Steam installation or
//! desktop session bus is shared. Games still run with this user's device permissions.
use crate::process::{create_folder_administrators_only, open_unfollowed};
use anyhow::{Context, Result, ensure};
use std::{
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
};

fn profile(home: &Path, name: &str) -> Result<PathBuf> {
    ensure!(
        butterpollo_config::config::valid_folder_id(name),
        "Invalid Steam profile name"
    );
    let mut path = home.to_owned();
    for component in [".rubylight-steam-profiles", name] {
        path.push(component);
        if let Err(error) = create_folder_administrators_only(&path)
            && error.kind() != std::io::ErrorKind::AlreadyExists
        {
            return Err(error.into());
        }
        let meta = open_unfollowed(&path, true)?.metadata()?;
        ensure!(
            meta.uid() == rustix::process::geteuid().as_raw() && meta.mode() & 0o077 == 0,
            "The Steam profile folder must belong to this user and be private"
        );
    }
    Ok(path)
}

pub(super) fn wrap(command: &mut Command, name: &str, layer: Option<&Path>) -> Result<()> {
    for program in ["/usr/bin/bwrap", "/usr/bin/dbus-run-session"] {
        ensure!(
            Path::new(program).is_file(),
            "A separate Steam profile requires {program}"
        );
    }
    let home = std::env::home_dir()
        .filter(|home| home.is_absolute() && home.parent().is_some())
        .context("The Steam profile needs a home directory")?;
    let private = profile(&home, name).context("Opening the private Steam home")?;
    // Only Gamescope knows its X and Wayland sockets. Bind them after it assigns them.
    // The paths and all game arguments remain separate positional parameters.
    command
        .args([
            "/bin/sh",
            "-ec",
            include_str!("steam_profile.sh"),
            "rubylight-steam",
        ])
        .arg(private)
        .arg(home)
        .arg(layer.unwrap_or_else(|| Path::new("")));
    Ok(())
}

#[test]
fn gamescope_profiles_are_private_and_never_follow_links() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let first = profile(&home, "Handheld").unwrap();
    assert_eq!(profile(&home, "Handheld").unwrap(), first);
    assert_ne!(profile(&home, "Other").unwrap(), first);
    for invalid in ["", "..", "desktop/user", "/root", "a b"] {
        assert!(profile(&home, invalid).is_err());
    }
    symlink(&home, first.with_file_name("Link")).unwrap();
    assert!(profile(&home, "Link").is_err());
    std::fs::set_permissions(&first, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(profile(&home, "Handheld").is_err());
}
