//! Localized couch menu text. Missing translations and unsupported glyphs use English.
use butterpollo_input_policy::couch_menu::font;
use serde_json::Value;
use std::sync::LazyLock;

static MENUS: LazyLock<serde_json::Map<String, Value>> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/couch_menu.json")))
        .expect("bundled couch menu JSON")
});

fn menu(locale: &str) -> Option<&'static Value> {
    let tag = locale.trim().replace('-', "_");
    let find = |name: &str| {
        MENUS
            .iter()
            .find(|(code, _)| code.eq_ignore_ascii_case(name))
            .map(|(_, text)| text)
    };
    find(&tag).or_else(|| tag.split_once('_').and_then(|(base, _)| find(base)))
}

pub(super) fn catalogue(locale: &str, path: &str) -> Option<String> {
    let key = path.strip_prefix("couch_menu/")?;
    let read = |text: &'static Value| {
        key.split('/')
            .try_fold(text, |entry, part| entry.get(part))?
            .as_str()
            .filter(|s| !s.is_empty())
    };
    menu(locale)
        .and_then(read)
        .filter(|s| font::uncovered(s).is_none())
        .or_else(|| read(&MENUS["en"]))
        .map(|text| host_wording(text, cfg!(target_os = "macos")))
}

/// The console calls this computer a Mac on macOS, and so does the menu.
fn host_wording(text: &str, mac: bool) -> String {
    if mac {
        text.replace("PC", "Mac")
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn couch_menu_catalogue_uses_all_latin1_locales_and_falls_back_for_non_latin1() {
        let english = catalogue("en", "couch_menu/title").expect("english couch_menu/title");
        for code in ["de", "es", "fr", "it", "pt", "pt_BR", "sv"] {
            let localized = catalogue(code, "couch_menu/title").expect("localized title");
            assert!(
                butterpollo_input_policy::couch_menu::font::uncovered(&localized).is_none(),
                "{code}: {localized:?}"
            );
            assert_ne!(localized, english, "{code} should use localized text");
        }
        // Regional tags fall back to their Latin-1 base locale.
        assert_eq!(
            catalogue("fr-CA", "couch_menu/title"),
            catalogue("fr", "couch_menu/title")
        );
        // Non-Latin-1 locales fall back to English so glyphs never render as boxes.
        for code in ["ja", "ko", "ru", "zh", "zh_TW", "uk"] {
            assert_eq!(catalogue(code, "couch_menu/title"), Some(english.clone()));
        }
    }

    #[test]
    fn a_mac_is_never_called_a_pc() {
        for (code, text) in MENUS.iter() {
            let read = |key: &str| text.get(key).and_then(Value::as_str);
            for key in ["end_session", "fail_command_permission", "curtain_warning"] {
                if let Some(text) = read(key) {
                    assert!(!host_wording(text, true).contains("PC"), "{code} {key}");
                    assert_eq!(host_wording(text, false), text);
                }
            }
        }
        assert_eq!(
            host_wording("Leave and restore PC", true),
            "Leave and restore Mac"
        );
        let shown = catalogue("en", "couch_menu/end_session").unwrap();
        assert_eq!(shown.contains("Mac"), cfg!(target_os = "macos"));
    }

    #[test]
    fn regional_variants_and_nested_labels_survive_bundling() {
        let path = "couch_menu/items/privacy_curtain";
        let title = catalogue("pt_BR", path).unwrap();
        assert_eq!(catalogue("  PT-br ", path).unwrap(), title);
        assert_eq!(menu("pt-BR"), MENUS.get("pt_BR"));
        assert_eq!(menu("pt-PT"), MENUS.get("pt"));
        assert_eq!(catalogue("unknown", path), catalogue("en", path));
        assert_eq!(catalogue("de", "couch_menu/not_a_key"), None);
    }
}
