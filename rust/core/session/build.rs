//! Compile the settings catalogue once. Keep the console-only help and examples out of the host.
#[path = "src/assist/keys.rs"]
mod keys;

use std::{env, fmt::Write, fs, path::PathBuf};
use toml::Value;

fn main() {
    println!("cargo:rerun-if-changed=../config/settings.toml");
    println!("cargo:rerun-if-changed=src/assist/keys.rs");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let catalog: toml::Table = include_str!("../config/settings.toml").parse().unwrap();
    let settings = catalog["setting"].as_array().unwrap();
    let fields: Vec<_> = settings
        .iter()
        .map(|s| {
            let category = s
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or_default();
            (
                s["key"].as_str().unwrap(),
                category,
                s["type"].as_str().unwrap(),
            )
        })
        .collect();
    fs::write(out.join("settings.rs"), format!("&{fields:?}")).unwrap();

    let mut defs = String::from("&[\n");
    for key in keys::KEYS {
        let s = settings
            .iter()
            .find(|s| s["key"].as_str() == Some(key))
            .unwrap_or_else(|| panic!("missing assistant setting {key}"));
        let text = |name: &str| s[name].as_str().unwrap();
        let kind = text("type");
        let label = text("label");
        let about = text("description");
        let default = &s["default"];
        let default = default
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| default.to_string());
        let options: Vec<_> = s
            .get("control")
            .and_then(|c| c.get("options"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|o| (o["value"].as_str().unwrap(), o["label"].as_str().unwrap()))
            .collect();
        writeln!(defs, "Definition {{ setting: {key:?}, kind: {kind:?}, label: {label:?}, about: {about:?}, default: {default:?}, options: &{options:?} }},").unwrap();
    }
    defs.push(']');
    fs::write(out.join("tunables.rs"), defs).unwrap();
}
