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

/// The app field with the game's settings from before the click, for the undo. Only the host
/// writes it ([`keep`]).
pub const BEFORE: &str = "hdr-display-before";

/// The settings the click writes for a display.
fn written(display: &str) -> [(&'static str, &str); 3] {
    [
        (hdr_picture::DISPLAY_OUTPUT, display),
        (hdr_picture::DISPLAY_MODE, "disabled"),
        (MONITOR_ACTION, "ensure_active"),
    ]
}

fn text<'a>(app: &'a App, key: &str) -> Option<&'a str> {
    app.extra.get(key).and_then(Value::as_str)
}

fn picture(app: &App) -> Option<&Value> {
    app.extra.get(OVERRIDES)?.get(hdr_picture::SETTING)
}

fn reads_hdr10(app: &App) -> bool {
    picture(app).and_then(Value::as_str) == Some(hdr_picture::HDR10)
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
/// display's name for the first two, and with `ready` whether the game is read as HDR10 and whether
/// there is a click to undo.
pub fn view(app: &App, plan: &Plan) -> Value {
    match plan {
        Plan::Ready(screen) => {
            json!({"state": "ready", "display": screen.name, "hdr10": reads_hdr10(app),
                "undo": remembers(app)})
        }
        Plan::PlayOn(screen) => json!({"state": "play", "display": screen.name}),
        Plan::Connect => json!({"state": "connect"}),
    }
}

/// Has `app` streamed from `screen` from its next start. The monitor is switched on when it is
/// off, as it is after a stream that turned the PC's monitors off. What was set before is saved
/// with the game for [`undo`]; a second click, for another display, keeps the first one's.
pub fn play_on(app: &mut App, screen: &Screen) {
    if stands(app, screen) {
        return;
    }
    let mut before = if remembers(app) {
        app.extra[BEFORE].clone()
    } else {
        let fields: serde_json::Map<String, Value> = written(&screen.id)
            .iter()
            .filter_map(|(key, _)| Some(((*key).into(), app.extra.get(*key)?.clone())))
            .collect();
        json!({"fields": fields, "picture": picture(app)})
    };
    before["display"] = json!(screen.id);
    app.extra.insert(BEFORE.into(), before);
    for (key, value) in written(&screen.id) {
        app.extra.insert(key.into(), json!(value));
    }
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
    stands_on(app, &screen.id)
}

fn stands_on(app: &App, display: &str) -> bool {
    written(display)
        .into_iter()
        .all(|(key, value)| text(app, key) == Some(value))
}

/// Whether `before`, a [`BEFORE`], belongs to the settings `app` has now.
fn belongs(app: &App, before: &Value) -> bool {
    before["fields"].is_object()
        && before["display"]
            .as_str()
            .is_some_and(|display| stands_on(app, display))
}

/// Whether [`undo`] has something to put back: a click whose settings still stand.
pub fn remembers(app: &App) -> bool {
    app.extra
        .get(BEFORE)
        .is_some_and(|before| belongs(app, before))
}

/// Puts back exactly what was set before [`play_on`], the reading of the picture too. Changes
/// nothing and says `false` without a click to undo: the settings are then the player's own.
pub fn undo(app: &mut App) -> bool {
    if !remembers(app) {
        return false;
    }
    let Some(before) = app.extra.remove(BEFORE) else {
        return false;
    };
    for (key, _) in written("") {
        match before["fields"].get(key) {
            Some(value) => app.extra.insert(key.into(), value.clone()),
            None => app.extra.remove(key),
        };
    }
    let earlier = Some(&before["picture"]).filter(|value| !value.is_null());
    if picture(app) != earlier {
        set_picture(app, earlier.cloned());
    }
    true
}

/// Carries the undo over when an editor or a script saves the game: `saved` is the library's.
/// What `app` says of it is dropped, and so is an undo whose settings the save changed.
pub fn keep(saved: Option<&App>, app: &mut App) {
    app.extra.remove(BEFORE);
    if let Some(before) = saved.and_then(|saved| saved.extra.get(BEFORE))
        && belongs(app, before)
    {
        app.extra.insert(BEFORE.into(), before.clone());
    }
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
            play_on(&mut game, &tv());
            assert!(stands(&game, &tv()));
            let ready = Plan::Ready(tv());
            assert_eq!(plan(&game, &screens), Some(ready.clone()));
            // HDR is still off in the game: its ordinary picture is not read as HDR10 yet.
            assert_eq!(
                view(&game, &ready),
                json!({"state": "ready", "display": "Living room TV", "hdr10": false, "undo": true})
            );
            read_as_hdr10(&mut game, true);
            assert_eq!(plan(&game, &screens), Some(ready.clone()));
            assert_eq!(view(&game, &ready)["hdr10"], true);
            assert!(stands(&game, &tv()), "the second click is no other change");
            crate::device_overrides::check_config_overrides(&game.extra[OVERRIDES], false).unwrap();
            assert!(undo(&mut game));
            assert_eq!(game.extra, original.extra);
            assert!(!undo(&mut game), "once");
        }
    }

    #[test]
    fn undo_leaves_the_players_own_settings_alone() {
        // Set up by hand, never clicked: there is nothing to undo.
        let own = app(json!({"name": "Atomfall", "display-output": "{tv}",
            "virtual-display-mode": "disabled", "config-overrides": {"hdr_picture": "hdr10"}}));
        let mut game = own.clone();
        assert_eq!(view(&game, &Plan::Ready(tv()))["undo"], false);
        assert!(!undo(&mut game));
        assert_eq!(game.extra, own.extra);
        // Changed since the click: the later choice stays.
        play_on(&mut game, &tv());
        game.extra
            .insert(hdr_picture::DISPLAY_OUTPUT.into(), json!("{desk}"));
        assert!(!stands(&game, &tv()));
        let changed = game.clone();
        assert!(!undo(&mut game));
        assert_eq!(game.extra, changed.extra);
        // The next click remembers that choice, not the one before it.
        play_on(&mut game, &tv());
        assert!(undo(&mut game));
        assert_eq!(game.extra[hdr_picture::DISPLAY_OUTPUT], "{desk}");
    }

    #[test]
    fn a_second_click_and_a_save_keep_the_first_memory() {
        let original = app(json!({"name": "Atomfall", "display-output": "{desk}"}));
        let mut game = original.clone();
        play_on(&mut game, &tv());
        play_on(&mut game, &tv());
        let mut other = tv();
        other.id = "{projector}".into();
        play_on(&mut game, &other);
        // An editor posts the game back without the memory, or with one of its own.
        for posted in [None, Some(json!({"display": "{projector}", "fields": {}}))] {
            let mut save = game.clone();
            save.extra.remove(BEFORE);
            if let Some(posted) = posted {
                save.extra.insert(BEFORE.into(), posted);
            }
            let mut copy = save.clone();
            keep(None, &mut copy);
            assert!(!remembers(&copy), "a new game has nothing to undo");
            keep(Some(&game), &mut save);
            assert!(undo(&mut save));
            assert_eq!(save.extra, original.extra);
        }
        // The save chose another display: the undo ends with it.
        let mut save = game.clone();
        save.extra
            .insert(hdr_picture::DISPLAY_OUTPUT.into(), json!("{desk}"));
        keep(Some(&game), &mut save);
        assert!(!save.extra.contains_key(BEFORE));
    }

    #[test]
    fn settings_in_an_unexpected_shape_are_no_panic() {
        let original = app(json!({"name": "Atomfall", "config-overrides": 5}));
        let mut odd = original.clone();
        play_on(&mut odd, &tv());
        assert!(undo(&mut odd));
        assert_eq!(odd.extra, original.extra);
        read_as_hdr10(&mut odd, true);
        assert!(reads_hdr10(&odd));
        read_as_hdr10(&mut odd, false);
        assert!(!reads_hdr10(&odd) && !odd.extra.contains_key(OVERRIDES));
        for before in [json!(5), json!({}), json!({"display": 1, "fields": {}})] {
            odd.extra.insert(BEFORE.into(), before);
            assert!(!undo(&mut odd));
        }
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
