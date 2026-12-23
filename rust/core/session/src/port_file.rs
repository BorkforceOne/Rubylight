//! The installed host's base port in a file of its own. Its settings are for administrators
//! ([`crate::private_files`]), but the launcher needs the port and runs as the user.
use crate::private_files::PORT_FILE as FILE;
use anyhow::{Result, ensure};
use butterpollo_config::config::{Config, Ports};
use std::path::Path;

/// Says which ports the installed host of `profile` uses, each time it starts. In the profile,
/// which users may read; spelled as in the settings, `port = 47989`.
pub fn write(profile: &Path, ports: &Ports) -> Result<()> {
    let text = format!("port = {}\n", ports.http);
    crate::state::atomic_write(&profile.join(FILE), text.as_bytes())
}

/// The settings with only the port the installed host of `profile` uses. Until a version that
/// writes the file has started once, the port is still taken from the settings themselves, which
/// fails once they are for administrators. So does a damaged file, which the host writes anew as it
/// starts: the default port, which it would stand for, may be another host's.
pub fn read(profile: &Path) -> Result<Config> {
    let file = profile.join(FILE);
    if !file.is_file() {
        return Config::load(&profile.join("sunshine.conf"));
    }
    let config = Config::load(&file)?;
    ensure!(
        config.get("port", "").parse() == Ok(config.port()?),
        "{} does not say the port",
        file.display()
    );
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_is_known_without_the_settings_and_nothing_else_is() {
        let profile = tempfile::tempdir().unwrap();
        let profile = profile.path();
        let settings = profile.join("sunshine.conf");
        let base = |config: &Config| config.ports().unwrap().http;
        assert_eq!(base(&read(profile).unwrap()), 47989, "a new profile");
        // As an earlier version leaves it.
        std::fs::write(&settings, "port = 48123\nsunshine_name = Den\n").unwrap();
        assert_eq!(base(&read(profile).unwrap()), 48123);

        write(profile, &Config::load(&settings).unwrap().ports().unwrap()).unwrap();
        assert_eq!(
            std::fs::read_to_string(profile.join(FILE)).unwrap(),
            "port = 48123\n"
        );
        // What the host uses counts, until it starts with another port.
        std::fs::write(&settings, "port = 48323\n").unwrap();
        assert_eq!(base(&read(profile).unwrap()), 48123);
        for damaged in ["", "port = \n", "port = 48\u{fffd}23\n", "port = 0\n"] {
            std::fs::write(profile.join(FILE), damaged).unwrap();
            assert!(read(profile).is_err(), "{damaged:?}");
        }
        write(profile, &Ports::from_base(48323)).unwrap();
        std::fs::remove_file(&settings).unwrap();
        assert_eq!(base(&read(profile).unwrap()), 48323);
        assert!(!crate::private_files::is_private(&profile.join(FILE)));
    }
}
