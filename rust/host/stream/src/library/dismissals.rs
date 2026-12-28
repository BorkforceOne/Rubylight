//! Keep one visible removal per tile. Store the other launcher’s identity
//! only when a complete catalogue identifies the same game unambiguously.
use super::{dismissed, library};
use butterpollo_session::playnite;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const EPIC: &str = "playnite-dismissed-epic";
const STEAM: &str = "playnite-dismissed-steam";

fn unresolved(document: &Value, keys: &[String]) -> HashSet<String> {
    keys.iter()
        .filter(|k| {
            k.starts_with("playnite:")
                && document[STEAM][k].is_null()
                && document[EPIC][k].is_null()
        })
        .cloned()
        .collect()
}

fn include_steam_aliases(document: &Value, keys: &mut Vec<String>) {
    if let Some(aliases) = document[STEAM].as_object() {
        let extra: Vec<_> = keys
            .iter()
            .filter_map(|key| aliases.get(key)?.as_str().map(str::to_owned))
            .collect();
        keys.extend(extra);
    }
}

/// Include existing Playnite tiles saved before the connector exported store
/// IDs. Leave those tiles untouched, including any edits and launch settings.
pub(crate) fn steam_exclusions(document: &Value, apps: &[Value]) -> Vec<String> {
    let mut keys = dismissed(document);
    // A previous connector may have left a Playnite GUID without its
    // store ID. Use the complete cached snapshot even if Steam runs first.
    let mut missing = unresolved(document, &keys);
    missing.extend(apps.iter().filter_map(|app| {
        let id = app["playnite-id"].as_str().filter(|s| !s.is_empty())?;
        app["playnite-steam-id"]
            .is_null()
            .then(|| library::playnite_dismissed_key(id))
    }));
    if !missing.is_empty() {
        crate::playnite::with_complete_games(|games| {
            keys.extend(games.iter().filter_map(|game| {
                let id = game.steam_id?;
                missing
                    .contains(&library::playnite_dismissed_key(&game.id))
                    .then(|| format!("steam:{id}"))
            }));
        });
    }
    include_steam_aliases(document, &mut keys);
    keys
}

/// A saved Playnite-only removal from an older profile has no store identity.
/// Recover it by the same Playnite GUID on the next complete export.
fn backfill(document: &mut Value, keys: &[String], games: &[playnite::Game]) -> bool {
    let missing = unresolved(document, keys);
    // Conversely, an incomplete export can have already added a game
    // dismissed through Steam. Keep its known GUID out of the next batch
    // even if that batch lacks store IDs again. Restoring clears both.
    let mut steam: HashMap<u32, _> = keys
        .iter()
        .filter(|key| document[STEAM][*key].is_null())
        .filter_map(|key| Some((key.strip_prefix("steam:")?.parse().ok()?, key)))
        .collect();
    if missing.is_empty() && steam.is_empty() {
        return false;
    }
    let imported: HashSet<_> = document["apps"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|app| library::synced_by(app, "playnite"))
        .filter_map(|app| app["playnite-id"].as_str())
        .map(library::playnite_dismissed_key)
        .collect();
    let mut changed = false;
    for game in games {
        let key = library::playnite_dismissed_key(&game.id);
        if let Some(id) = game.steam_id
            && imported.contains(&key)
            && let Some(store) = steam.remove(&id)
        {
            document[STEAM][store] = json!(key);
            changed = true;
        }
        if !missing.contains(key.as_str()) {
            continue;
        }
        if let Some(id) = game.steam_id {
            document[STEAM][key] = json!(format!("steam:{id}"));
        } else if epic_plugin(game) && !game.name.is_empty() {
            document[EPIC][key] = json!({"title":library::name_key(&game.name)});
        } else {
            continue;
        }
        changed = true;
    }
    changed
}

fn epic_plugin(game: &playnite::Game) -> bool {
    library::Source::of_playnite_plugin(&game.plugin_name) == Some(library::Source::Epic)
}

/// From a removed Epic launcher tile to its later Playnite export.
pub(crate) fn playnite_dismissals(
    document: &mut Value,
    games: &[playnite::Game],
    complete: bool,
) -> (Vec<String>, bool) {
    let mut keys = dismissed(document);
    let mut changed = complete && backfill(document, &keys, games);
    include_steam_aliases(document, &mut keys);
    if !keys.iter().any(|k| k.starts_with("epic:")) {
        return (keys, changed);
    }
    let mut titles: HashMap<String, Vec<String>> = HashMap::new();
    for game in games.iter().filter(|g| epic_plugin(g)) {
        titles
            .entry(library::name_key(&game.name))
            .or_default()
            .push(library::playnite_dismissed_key(&game.id));
    }
    let mut extra = vec![];
    for key in keys.iter().filter(|k| k.starts_with("epic:")) {
        let alias = &document[EPIC][key];
        if let Some(id) = alias["playnite"].as_str() {
            extra.push(id.to_owned());
        } else if let Some(ids) = alias["title"].as_str().and_then(|title| titles.get(title)) {
            if !complete {
                extra.extend_from_slice(ids);
            } else if let [id] = ids.as_slice() {
                document[EPIC][key]["playnite"] = json!(id);
                extra.push(id.clone());
                changed = true;
            }
        }
    }
    keys.extend(extra);
    (keys, changed)
}

/// A renamed Playnite tile may predate the original-title field. Suppress
/// only an unambiguous Epic installation, without editing the saved tile
/// or recording a dismissal.
pub(crate) fn epic_exclusions(
    document: &mut Value,
    apps: &[Value],
    games: &[library::Game],
    read: &[library::Source],
) -> (Vec<String>, bool) {
    let (mut keys, changed) = launcher_dismissals(document, games, read);
    if !read.contains(&library::Source::Epic) {
        return (keys, changed);
    }
    let ids: HashSet<_> = apps
        .iter()
        .filter_map(|app| app["playnite-id"].as_str().filter(|id| !id.is_empty()))
        .map(library::playnite_dismissed_key)
        .collect();
    if !ids.is_empty() {
        crate::playnite::with_complete_games(|catalog| {
            let titles = library::epic_titles(games);
            let mut owners = HashMap::new();
            for game in catalog.iter().filter(|game| epic_plugin(game)) {
                let name = library::name_key(&game.name);
                if let Some(Some(id)) = titles.get(&name) {
                    owners
                        .entry(*id)
                        .and_modify(|owner| *owner = None)
                        .or_insert(Some(game));
                }
            }
            for (id, game) in owners {
                if game.is_some_and(|game| ids.contains(&library::playnite_dismissed_key(&game.id)))
                {
                    keys.push(library::dismissed_key(library::Source::Epic, id));
                }
            }
        });
    }
    (keys, changed)
}

/// From a removed Playnite tile to its Epic manifest. An incomplete scan
/// can defer an addition, but can never bind a title to an installation.
pub(super) fn launcher_dismissals(
    document: &mut Value,
    games: &[library::Game],
    read: &[library::Source],
) -> (Vec<String>, bool) {
    let mut keys = dismissed(document);
    let mut changed = keys.iter().any(|key| key.starts_with("playnite:"))
        && crate::playnite::with_complete_games(|games| backfill(document, &keys, games))
            .unwrap_or(false);
    let Some(aliases) = document.get_mut(EPIC).and_then(Value::as_object_mut) else {
        return (keys, changed);
    };
    let titles = read
        .contains(&library::Source::Epic)
        .then(|| library::epic_titles(games));
    let mut extra = vec![];
    let mut pending = HashSet::new();
    for key in keys.iter().filter(|k| k.starts_with("playnite:")) {
        let Some(alias) = aliases.get_mut(key) else {
            continue;
        };
        if let Some(id) = alias["id"].as_str() {
            extra.push(library::dismissed_key(library::Source::Epic, id));
        } else if let Some(title) = alias["title"].as_str() {
            if let Some(Some(id)) = titles.as_ref().and_then(|titles| titles.get(title)) {
                alias["id"] = json!(id);
                extra.push(library::dismissed_key(library::Source::Epic, id));
                changed = true;
            } else if titles.is_none() {
                pending.insert(title.to_owned());
            }
        }
    }
    if !pending.is_empty() {
        extra.extend(
            games
                .iter()
                .filter(|game| {
                    game.source == library::Source::Epic
                        && pending.contains(&library::name_key(&game.name))
                })
                .map(|game| library::dismissed_key(game.source, &game.id)),
        );
    }
    keys.extend(extra);
    (keys, changed)
}

/// A restore or explicit import clears the associated dismissal too.
pub(super) fn undismiss(document: &mut Value, chosen: Option<&HashSet<String>>) -> usize {
    let mut kept = dismissed(document);
    let before = kept.len();
    kept.retain(|key| {
        let alias = &document[EPIC][key];
        let remove = chosen.is_none_or(|selected| {
            selected.contains(library::install_identity(key).as_ref())
                || document[STEAM][key]
                    .as_str()
                    .is_some_and(|id| selected.contains(id))
                || alias["playnite"]
                    .as_str()
                    .is_some_and(|id| selected.contains(id))
                || alias["id"].as_str().is_some_and(|id| {
                    selected.contains(&library::dismissed_key(
                        library::Source::Epic,
                        &library::Source::Epic.install_key(id),
                    ))
                })
        });
        if remove {
            for field in [STEAM, EPIC] {
                if let Some(map) = document.get_mut(field).and_then(Value::as_object_mut) {
                    map.remove(key);
                }
            }
        }
        !remove
    });
    let count = before - kept.len();
    if count > 0 {
        document[library::DISMISSED] = json!(kept);
    }
    count
}

/// Remember the games deleted from the library, whoever added the apps.
pub fn dismiss(document: &mut Value, apps: &[Value]) {
    let mut list = dismissed(document);
    let before = list.len();
    let mut known: HashSet<String> = list.iter().cloned().collect();
    for app in apps {
        if let Some(id) = app["playnite-id"].as_str() {
            let key = library::playnite_dismissed_key(id);
            if let Some(steam) = app["playnite-steam-id"].as_str() {
                document[STEAM][key] = json!(format!("steam:{steam}"));
            } else if let Some(title) = library::playnite_epic_title(app) {
                document[EPIC][key] = json!({"title":title});
            }
        }
        if let Some(title) = library::launcher_epic_title(app)
            && let Some(id) = app["launcher-id"].as_str()
        {
            document[EPIC][library::dismissed_key(library::Source::Epic, id)] =
                json!({"title":title});
        }
        for key in library::dismissal_keys(app) {
            if known.insert(key.clone()) {
                list.push(key);
            }
        }
    }
    if list.len() != before {
        document[library::DISMISSED] = json!(list);
    }
}
