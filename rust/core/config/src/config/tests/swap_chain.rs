//! The four choices of `virtual_display_d3d12`, their words, and how each is saved.
use super::*;
use crate::config::{SwapChainChoice as Choice, VIRTUAL_DISPLAY_D3D12 as KEY};
use serde_json::json;

/// Everything 8.1.6 took for this setting, and what it did with it.
const RELEASED: &[(&str, Choice)] = &[
    ("", Choice::Automatic),
    ("auto", Choice::Automatic),
    ("enabled", Choice::On),
    ("true", Choice::On),
    ("yes", Choice::On),
    ("on", Choice::On),
    ("1", Choice::On),
    ("disabled", Choice::Off),
    ("disable", Choice::Off),
    ("false", Choice::Off),
    ("no", Choice::Off),
    ("off", Choice::Off),
    ("0", Choice::Off),
];

fn spelled(word: &str) -> Vec<String> {
    let mut all = vec![
        word.to_owned(),
        format!("  {word}\t"),
        format!("\"{word}\""),
        format!("\" {word} \""),
    ];
    if word != "auto" {
        all.push(word.to_ascii_uppercase());
    }
    all
}

#[test]
fn automatic_and_direct_allow_conversion_but_saved_switches_do_not() {
    for &(word, meant) in RELEASED {
        for text in spelled(word) {
            let read = Choice::parse(&text);
            assert_eq!(read, Some(meant), "{text:?}");
            assert_eq!(meant.converts(), meant == Choice::Automatic, "{text:?}");
        }
    }
    for word in ["enable", "direct"] {
        for text in spelled(word) {
            assert_eq!(Choice::parse(&text), Some(Choice::Direct), "{text:?}");
        }
    }
    assert!(Choice::Direct.converts());
    for word in ["sometimes", "enables", "direct conversion", "2", "enable d"] {
        assert_eq!(Choice::parse(word), None, "{word}");
        let config = Config::parse(&format!("{KEY} = {word}\n")).unwrap();
        let error = config.validate_catalog_values().unwrap_err().to_string();
        assert!(error.contains("enable"), "{word}: {error}");
        assert_eq!(Choice::of(&config), Choice::default(), "{word}");
    }
    assert_eq!(Choice::default(), Choice::Automatic);
    assert_eq!(Choice::of(&Config::default()), Choice::default());
    let blank = Config::parse(&format!("{KEY} = \"\"\n")).unwrap();
    assert_eq!(Choice::of(&blank), Choice::default());
}

/// 8.1.6 reads the saved word as On and saves it back; it refuses `direct`. Measured with its own
/// code, whose reader is still [`parse_boolean`] and `auto`.
#[test]
fn the_saved_word_is_one_that_older_releases_take_as_on() {
    assert_eq!(parse_boolean(DIRECT_CONVERSION), Some(true));
    assert_eq!(parse_boolean("direct"), None);
}

#[test]
fn every_way_to_save_direct_conversion_writes_the_same_word() {
    for word in [
        "direct",
        "Direct",
        "\"direct\"",
        "enable",
        "ENABLE",
        " enable ",
    ] {
        let (file, retired) = Config::parse_retiring(&format!("{KEY} = {word}\n")).unwrap();
        assert_eq!(file.text(), format!("{KEY} = enable\n"), "{word}");
        assert!(retired.is_empty(), "nothing was retired: {word}");

        let mut patched = Config::default();
        let sent = json!({KEY: word});
        patched.update(sent.as_object().unwrap()).unwrap();
        assert_eq!(patched.get(KEY, ""), "enable", "{word}");

        let mut layer = json!({KEY: word, "max_bitrate": 20000});
        migrate_overrides(layer.as_object_mut().unwrap());
        assert_eq!(
            layer,
            json!({KEY: "enable", "max_bitrate": 20000}),
            "{word}"
        );

        let mut app = json!({
            "config-overrides": {KEY: word},
            "device-overrides": {"tv": {"config-overrides": {KEY: word}}},
        });
        migrate_app(app.as_object_mut().unwrap());
        assert_eq!(app["config-overrides"][KEY], "enable");
        assert_eq!(
            app["device-overrides"]["tv"]["config-overrides"][KEY],
            "enable"
        );
    }
    // What was saved for the copy or D3D11 stays as it is written.
    for &(word, _) in RELEASED.iter().filter(|(word, _)| !word.is_empty()) {
        let mut config = Config::parse(&format!("{KEY} = {word}\n")).unwrap();
        assert_eq!(config.get(KEY, ""), word);
        assert!(config.validate_catalog_values().is_ok(), "{word}");
        config
            .update(json!({"max_bitrate": 30000}).as_object().unwrap())
            .unwrap();
        assert_eq!(config.get(KEY, ""), word);
    }
}

/// 8.1.7, then 8.1.6 saving something else or On, then 8.1.7 again.
#[test]
fn going_back_and_forth_keeps_the_choice_unless_it_was_changed() {
    let kept = Config::parse(&format!("max_bitrate = 1000\n{KEY} = enable\n")).unwrap();
    assert_eq!(Choice::of(&kept), Choice::Direct);
    let changed = Config::parse(&format!("{KEY} = enabled\n")).unwrap();
    assert_eq!(Choice::of(&changed), Choice::On);
}
