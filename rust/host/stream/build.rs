//! Embed only the on-screen menu text in the host. The web console builds its own dictionaries.
use serde_json::Value;
use std::{env, fs, path::PathBuf};

fn main() {
    // The menu font covers these translations. Unsupported glyphs fall back to English at lookup.
    let mut menus = serde_json::Map::new();
    for lang in ["en", "de", "es", "fr", "it", "pt", "pt_BR", "sv"] {
        let path = format!("../../assets/locale/{lang}.json");
        println!("cargo:rerun-if-changed={path}");
        let mut catalogue: Value = serde_json::from_slice(&fs::read(&path).unwrap())
            .unwrap_or_else(|error| panic!("{path}: {error}"));
        let mut menu = catalogue["couch_menu"].take();
        for key in ["clipboard_read", "clipboard_set"] {
            menu[key] = catalogue["permissions"][key].take();
        }
        menus.insert(lang.into(), menu);
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(
        out.join("couch_menu.json"),
        serde_json::to_vec(&menus).unwrap(),
    )
    .unwrap();
}
