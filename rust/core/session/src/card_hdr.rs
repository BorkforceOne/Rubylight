//! One click for the games of `butterpollo_media_policy::hdr_picture`: stream this game from the
//! PC's real HDR display, saved as the game's own settings, and back. The console and the Stream
//! Doctor's `hdr_display` remedy both use it. Reading its picture as HDR10 is a click of its own
//! ([`read_as_hdr10`]): until the player turns HDR on in the game, its picture is an ordinary
//! one, and read as HDR10 its white would be 10000 nits.
use crate::state::App;
use butterpollo_media_policy::hdr_picture::{self, Plan, Screen};
use serde_json::{Value, json};

const OVERRIDES: &str = "config-overrides";
const MONITOR_ACTION: &str = "dd-configuration-option";

/// The read-time app field with the console's [`view`]. Never stored.
pub const VIEW: &str = "hdr-display";

/// A game's settings from before the click.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Before {
    fields: Vec<(&'static str, Option<Value>)>,
    picture: Option<Value>,
}

fn text<'a>(app: &'a App, key: &str) -> Option<&'a str> {
    app.extra.get(key).and_then(Value::as_str)
}

fn reads_hdr10(app: &App) -> bool {
    app.extra
        .get(OVERRIDES)
        .and_then(|overrides| overrides.get(hdr_picture::SETTING))
        .and_then(Value::as_str)
        == Some(hdr_picture::HDR10)
}

/// What to do for `app`, `None` when it is not one of these games.
pub fn plan(app: &App, screens: &[Screen]) -> Option<Plan> {
    crate::native::card_hdr_game(app)?;
    Some(hdr_picture::plan(
        screens,
        text(app, hdr_picture::DISPLAY_OUTPUT),
        text(app, hdr_picture::DISPLAY_MODE) == Some("disabled"),
    ))
}

/// The plan for `app` as the console reads it: `state` is `ready`, `play` or `connect`, with the
/// display's name for the first two, and with `ready` whether the game is read as HDR10.
pub fn view(app: &App, plan: &Plan) -> Value {
    match plan {
        Plan::Ready(screen) => {
            json!({"state": "ready", "display": screen.name, "hdr10": reads_hdr10(app)})
        }
        Plan::PlayOn(screen) => json!({"state": "play", "display": screen.name}),
        Plan::Connect => json!({"state": "connect"}),
    }
}

/// Has `app` streamed from `screen` from its next start. The monitor is switched on when it is
/// off, as it is after a stream that turned the PC's monitors off.
pub fn play_on(app: &mut App, screen: &Screen) -> Before {
    let wanted = [
        (hdr_picture::DISPLAY_OUTPUT, json!(screen.id)),
        (hdr_picture::DISPLAY_MODE, json!("disabled")),
        (MONITOR_ACTION, json!("ensure_active")),
    ];
    let fields = wanted
        .into_iter()
        .map(|(key, value)| (key, app.extra.insert(key.into(), value)))
        .collect();
    let picture = app
        .extra
        .get(OVERRIDES)
        .and_then(|overrides| overrides.get(hdr_picture::SETTING))
        .cloned();
    Before { fields, picture }
}

/// Has the picture of `app` read as HDR10, or again as the host's own setting says.
pub fn read_as_hdr10(app: &mut App, on: bool) {
    set_picture(app, on.then(|| json!(hdr_picture::HDR10)));
}

fn set_picture(app: &mut App, value: Option<Value>) {
    let overrides = app
        .extra
        .entry(OVERRIDES.into())
        .or_insert_with(|| json!({}));
    if !overrides.is_object() {
        *overrides = json!({});
    }
    let empty = overrides.as_object_mut().is_some_and(|overrides| {
        match value {
            Some(value) => overrides.insert(hdr_picture::SETTING.into(), value),
            None => overrides.remove(hdr_picture::SETTING),
        };
        overrides.is_empty()
    });
    if empty {
        app.extra.remove(OVERRIDES);
    }
}

/// Whether the settings [`play_on`] wrote still stand: an undo must not overwrite a later change.
pub fn stands(app: &App, screen: &Screen) -> bool {
    text(app, hdr_picture::DISPLAY_OUTPUT) == Some(&screen.id)
        && text(app, hdr_picture::DISPLAY_MODE) == Some("disabled")
        && text(app, MONITOR_ACTION) == Some("ensure_active")
}

/// Puts the settings from before [`play_on`] back, the reading as HDR10 too: a virtual display
/// shows an ordinary picture of these games.
pub fn restore(app: &mut App, before: &Before) {
    for (key, value) in &before.fields {
        put(&mut app.extra, key, value.clone());
    }
    set_picture(app, before.picture.clone());
}

/// The host's own settings again, for the console's Undo of a click it no longer remembers.
pub fn forget(app: &mut App) {
    restore(
        app,
        &Before {
            fields: [
                hdr_picture::DISPLAY_OUTPUT,
                hdr_picture::DISPLAY_MODE,
                MONITOR_ACTION,
            ]
            .map(|key| (key, None))
            .to_vec(),
            picture: None,
        },
    );
}

fn put(extra: &mut std::collections::BTreeMap<String, Value>, key: &str, value: Option<Value>) {
    match value {
        Some(value) => extra.insert(key.into(), value),
        None => extra.remove(key),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(value: Value) -> App {
        serde_json::from_value(value).unwrap()
    }
    fn tv() -> Screen {
        Screen {
            id: "{tv}".into(),
            name: "Living room TV".into(),
            real: true,
            hdr: true,
            primary: false,
        }
    }

    #[test]
    fn games_are_found_by_steam_id_program_and_name() {
        for value in [
            json!({"name": "Anything", "steam-id": "1245620"}),
            json!({"name": "x", "cmd": r#""D:\ELDEN RING\Game\eldenring.exe" -fullscreen"#}),
            json!({"name": "x", "cmd": r"D:\ELDEN RING\Game\EldenRing.exe -fullscreen"}),
            json!({"name": "ELDEN RING"}),
        ] {
            assert!(plan(&app(value.clone()), &[]).is_some(), "{value}");
        }
        for value in [
            json!({"name": "ELDEN RING", "steam-id": "570"}),
            json!({"name": "Dota 2", "cmd": "dota2"}),
            json!({"name": "é", "cmd": "\"é"}),
        ] {
            assert_eq!(plan(&app(value.clone()), &[tv()]), None, "{value}");
        }
    }

    #[test]
    fn a_click_makes_the_plan_ready_and_undo_leaves_no_trace() {
        for before in [
            json!({"name": "Sekiro", "steam-id": 814380}),
            json!({"name": "Sekiro", "steam-id": 814380, "display-output": "{old}",
                "virtual-display-mode": "per_client", "dd-configuration-option": "verify_only",
                "config-overrides": {"hdr_picture": "windows", "max_bitrate": 50000}}),
            json!({"name": "Sekiro", "steam-id": 814380, "config-overrides": {"max_bitrate": 1}}),
        ] {
            let original = app(before);
            let mut game = original.clone();
            let screens = [tv()];
            assert_eq!(plan(&game, &screens), Some(Plan::PlayOn(tv())));
            assert!(!stands(&game, &tv()));
            let undo = play_on(&mut game, &tv());
            assert!(stands(&game, &tv()));
            let ready = Plan::Ready(tv());
            assert_eq!(plan(&game, &screens), Some(ready.clone()));
            // HDR is still off in the game: its ordinary picture is not read as HDR10 yet.
            assert_eq!(
                view(&game, &ready),
                json!({"state": "ready", "display": "Living room TV", "hdr10": false})
            );
            read_as_hdr10(&mut game, true);
            assert_eq!(plan(&game, &screens), Some(ready.clone()));
            assert_eq!(view(&game, &ready)["hdr10"], true);
            assert!(stands(&game, &tv()), "the second click is no other change");
            crate::device_overrides::check_config_overrides(&game.extra[OVERRIDES], false).unwrap();
            restore(&mut game, &undo);
            assert_eq!(game.extra, original.extra);
        }
    }

    #[test]
    fn a_later_change_is_seen_and_forgetting_keeps_other_settings() {
        let mut game = app(json!({"name": "Atomfall", "config-overrides": {"max_bitrate": 1}}));
        play_on(&mut game, &tv());
        read_as_hdr10(&mut game, true);
        game.extra
            .insert(hdr_picture::DISPLAY_OUTPUT.into(), json!("{desk}"));
        assert!(!stands(&game, &tv()));
        forget(&mut game);
        assert_eq!(game.extra.len(), 1);
        assert_eq!(game.extra[OVERRIDES], json!({"max_bitrate": 1}));
        // Settings in an unexpected shape are replaced, not a panic.
        let mut odd = app(json!({"name": "Atomfall", "config-overrides": 5}));
        play_on(&mut odd, &tv());
        assert!(stands(&odd, &tv()));
        read_as_hdr10(&mut odd, true);
        assert!(reads_hdr10(&odd));
        read_as_hdr10(&mut odd, false);
        assert!(!reads_hdr10(&odd) && !odd.extra.contains_key(OVERRIDES));
    }

    #[test]
    fn without_a_real_hdr_display_the_view_says_connect() {
        let game = app(json!({"name": "Atomfall"}));
        let mut virtual_one = tv();
        virtual_one.real = false;
        let plan = plan(&game, &[virtual_one]).unwrap();
        assert_eq!(view(&game, &plan), json!({"state": "connect"}));
    }
}
