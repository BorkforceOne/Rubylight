//! The names the settings give the profile's private files. The host reads the same settings with
//! `butterpollo_config`, which setup only has in its tests.
use super::side_by_side::conf_text;
use std::path::{Path, PathBuf};

/// The settings that name the paired devices, the console's sign-in and the key.
const SETTINGS: [&str; 3] = ["file_state", "credentials_file", "pkey"];

/// The private files the settings of `profile` name in the folder it is in, spelled as Windows
/// lists them. Files elsewhere have rights setup doesn't change.
pub(super) fn named_files(profile: &Path) -> Vec<PathBuf> {
    let text = conf_text(profile);
    let Some(root) = profile.parent() else {
        return Vec::new();
    };
    SETTINGS
        .iter()
        .filter_map(|key| setting(&text, key))
        .filter_map(|name| within(&[profile, root], &profile.join(name)))
        .collect()
}

/// `path` as a path below the first of `folders` it is in, each of which may be a link itself; None
/// if it is elsewhere or its folder isn't there.
fn within(folders: &[&Path], path: &Path) -> Option<PathBuf> {
    let real = path.canonicalize().ok().or_else(|| {
        let folder = path.parent()?.canonicalize().ok()?;
        Some(folder.join(path.file_name()?))
    })?;
    // A folder, or the profile itself, is no file the host can keep there.
    if real.is_dir() {
        return None;
    }
    folders.iter().find_map(|folder| {
        let below = real.strip_prefix(folder.canonicalize().ok()?).ok()?;
        Some(folder.join(below))
    })
}

/// The value of `key` in the settings `text`, as the host reads it: the first one that isn't empty,
/// without a comment and quotes.
fn setting<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let value = text
        .lines()
        .filter_map(|line| without_comment(line).trim().split_once('='))
        .filter(|(name, _)| {
            let name = name.trim();
            name.trim_start_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) == key
        })
        .map(|(_, value)| value.trim())
        .find(|value| !value.is_empty())?;
    let unquoted = value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(value)
        .trim();
    (!unquoted.is_empty()).then_some(unquoted)
}

/// `line` up to a `#` outside quotes.
fn without_comment(line: &str) -> &str {
    let (mut quoted, mut escaped) = (false, false);
    for (at, c) in line.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '#' if !quoted => return &line[..at],
            _ => {}
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_name_is_read_as_the_host_reads_it() {
        let folder = Path::new("config");
        for text in [
            "",
            "file_state = devices.json",
            "file_state=\"my devices # 1.json\" # mine",
            "file_state = devices.json # mine",
            "# file_state = devices.json",
            "file_state = one.json\nfile_state = two.json",
            "file_state =\nfile_state = two.json",
            "file_state = one.json\nfile_state =",
            "file_state = \"\"\nfile_state = two.json",
            "file_state = one.json\nfile_state = \"\"",
            "- file_state = devices.json\r\nport = 1\r\n",
            "my_file_state = devices.json",
            "file_state = \"D:\\data\\devices.json\" # mine",
            "file_state = data\\devices.json",
        ] {
            let host = butterpollo_config::config::Config::parse(text).unwrap();
            assert_eq!(
                folder.join(setting(text, "file_state").unwrap_or("default")),
                host.path("file_state", folder, "default"),
                "{text}"
            );
        }
    }

    #[test]
    fn only_files_in_the_installed_hosts_folder_are_named() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("Butterpollo");
        let profile = root.join("config");
        std::fs::create_dir_all(profile.join("keys"))?;
        std::fs::write(profile.join("keys/host.pem"), b"key")?;
        let settings = "file_state = data/../devices.json\ncredentials_file = ../../signin.json\npkey = keys/host.pem\n";
        std::fs::write(profile.join("sunshine.conf"), settings)?;
        std::fs::create_dir(profile.join("data"))?;
        assert_eq!(
            named_files(&profile),
            [
                profile.join("devices.json"),
                profile.join("keys").join("host.pem")
            ]
        );
        std::fs::write(profile.join("sunshine.conf"), "pkey = .\n")?;
        assert!(named_files(&profile).is_empty());
        Ok(())
    }
}
