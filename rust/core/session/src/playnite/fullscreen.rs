//! Playnite's own couch launcher. Library import and its plugin are optional.
use super::{drop_written_exit_timeout, field};
use crate::{library, state::App};
use serde_json::{Value, json};

const NAME: &str = "Playnite (Fullscreen)";
pub const FULLSCREEN_KEY: &str = "playnite:fullscreen";

pub fn wants_fullscreen(settings: &super::Settings, found: bool, document: &Value) -> bool {
    settings.enabled
        && settings.fullscreen_entry.unwrap_or(found)
        && !document[library::DISMISSED]
            .as_array()
            .is_some_and(|list| list.iter().any(|key| key == FULLSCREEN_KEY))
}

fn marked(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64() == Some(1),
        Some(Value::String(s)) => matches!(s.to_ascii_lowercase().as_str(), "true" | "1" | "yes"),
        _ => false,
    }
}

fn equivalent(name: &str, cmd: &str, detached: Option<&Value>) -> bool {
    if [NAME, "Playnite Fullscreen", "Playnite Big Picture"]
        .iter()
        .any(|title| name.trim().eq_ignore_ascii_case(title))
    {
        return true;
    }
    command(cmd)
        || detached
            .and_then(Value::as_array)
            .is_some_and(|commands| commands.iter().filter_map(Value::as_str).any(command))
}

fn command(cmd: &str) -> bool {
    let cmd = cmd.to_ascii_lowercase();
    cmd.contains("playnite.fullscreenapp.exe")
        || (cmd.contains("playnite-launcher") && cmd.contains("--fullscreen"))
        || (cmd.contains("playnite") && cmd.contains("--startfullscreen"))
}

pub(crate) fn is_entry(app: &Value) -> bool {
    marked(app.get("playnite-fullscreen"))
        || equivalent(field(app, "name"), field(app, "cmd"), app.get("detached"))
}

// Only the exact defaults we wrote, including the host's older timeout, may be removed.
// A name, cover, command, profile or any other customization belongs to the player.
fn untouched(app: &Value) -> bool {
    marked(app.get("playnite-fullscreen"))
        && app["name"] == NAME
        && app.as_object().is_some_and(|fields| {
            fields.iter().all(|(key, value)| match key.as_str() {
                "name" | "uuid" | "id" | "playnite-fullscreen" => true,
                "cmd" | "working-dir" => value == "",
                "prep-cmd" => value.as_array().is_some_and(Vec::is_empty),
                "image-path" => value == "playnite_boxart.png",
                "auto-detach" | "wait-all" => value == true,
                "exit-timeout" => value == 10,
                _ => false,
            })
        })
}

/// The idle tick should neither serialize a library nor take its write lock unless it changed.
pub fn fullscreen_entry_due(apps: &[App], wanted: bool) -> bool {
    let mut present = false;
    for app in apps {
        if marked(app.extra.get("playnite-fullscreen")) {
            if (!wanted || app.extra.get("exit-timeout").and_then(Value::as_u64) == Some(10))
                && serde_json::to_value(app).is_ok_and(|value| untouched(&value))
            {
                return true;
            }
            present = true;
        } else if wanted && !present {
            present = equivalent(&app.name, &app.cmd, app.extra.get("detached"));
        }
    }
    wanted && !present
}

pub fn fullscreen_entry(apps: &mut Vec<Value>, wanted: bool) -> bool {
    if !wanted {
        let before = apps.len();
        apps.retain(|app| !untouched(app));
        return apps.len() != before;
    }
    if apps.iter().any(is_entry) {
        let mut changed = false;
        for app in apps.iter_mut().filter(|app| untouched(app)) {
            if let Some(fields) = app.as_object_mut() {
                changed |= drop_written_exit_timeout(fields);
            }
        }
        return changed;
    }
    let after_steam = apps
        .iter()
        .position(|app| {
            let name = field(app, "name");
            name.eq_ignore_ascii_case("Steam Big Picture")
                || name.eq_ignore_ascii_case("Big Picture")
        })
        .map_or(apps.len(), |index| index + 1);
    apps.insert(
        after_steam,
        json!({
            "name": NAME,
            "uuid": uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, b"rubylight:library:playnite:fullscreen").to_string(),
            "image-path": "playnite_boxart.png",
            "playnite-fullscreen": true,
            "auto-detach": true,
            "wait-all": true,
        }),
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playnite::Settings;
    use butterpollo_config::config::Config;

    #[test]
    fn automatic_follows_the_install_but_respects_saved_choices_and_deletion() {
        for (saved, present, missing) in [
            ("", true, false),
            ("auto", true, false),
            ("true", true, true),
            ("on", true, true),
            ("false", false, false),
            ("0", false, false),
        ] {
            let config =
                Config::parse(&format!("playnite_fullscreen_entry_enabled={saved}")).unwrap();
            let mut settings = Settings::from_config(&config);
            assert_eq!(
                wants_fullscreen(&settings, true, &json!({})),
                present,
                "{saved}"
            );
            assert_eq!(
                wants_fullscreen(&settings, false, &json!({})),
                missing,
                "{saved}"
            );
            let deleted = json!({library::DISMISSED:[FULLSCREEN_KEY]});
            assert!(!wants_fullscreen(&settings, true, &deleted));
            settings.enabled = false;
            assert!(!wants_fullscreen(&settings, true, &json!({})));
        }
    }

    #[test]
    fn a_detached_fullscreen_command_is_already_a_menu() {
        let custom = json!({"name":"My console", "detached":[r#""D:\Playnite\Playnite.FullscreenApp.exe""#]});
        let app = serde_json::from_value(custom.clone()).unwrap();
        assert!(!fullscreen_entry_due(&[app], true));
        assert!(!fullscreen_entry(&mut vec![custom.clone()], true));
        assert_eq!(library::dismissal_keys(&custom), [FULLSCREEN_KEY]);
    }

    #[test]
    fn fullscreen_is_next_to_steam_remembered_on_delete_and_keeps_edits() {
        let mut apps = vec![json!({"name":"Steam Big Picture"}), json!({"name":"Racer"})];
        assert!(fullscreen_entry(&mut apps, true));
        assert_eq!(apps[1]["name"], "Playnite (Fullscreen)");
        assert_eq!(library::dismissal_keys(&apps[1]), ["playnite:fullscreen"]);
        for (field, value) in [
            ("name", json!("My library")),
            ("image-path", json!("covers/mine.png")),
            ("cmd", json!("start.bat")),
            ("exit-timeout", json!(31)),
            ("overrides", json!({"fps":60})),
        ] {
            let mut edited = apps.clone();
            edited[1][field] = value;
            assert!(!fullscreen_entry(&mut edited, false), "{field}");
            assert!(!fullscreen_entry(&mut edited, true), "{field}");
        }
    }
}
