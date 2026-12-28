//! Keep one visible removal per tile. Store the other launcher’s identity
//! only when a complete catalogue identifies the same game unambiguously.
use super::{dismissed, library};
use butterpollo_session::{playnite, steam};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const EPIC: &str = "playnite-dismissed-epic";
const STEAM: &str = "playnite-dismissed-steam";
const LINKS: &str = "playnite-steam-ids";

/// Restore a previously confirmed match when this export omits the store ID.
pub(crate) fn resolve_steam(document: &Value, games: &mut [playnite::Game]) {
    if !document[LINKS].is_object() {
        return;
    }
    for game in games {
        if game.steam_id.is_none()
            && library::Source::of_playnite_plugin(&game.plugin_name)
                .is_none_or(|source| source == library::Source::Steam)
        {
            game.steam_id = saved_steam(document, &library::playnite_dismissed_key(&game.id));
        }
    }
}

/// Record the surviving owners after handover. Otherwise a renamed automatic
/// tile would acquire its profile links one full sync too late.
pub(crate) fn remember_steam(
    document: &mut Value,
    apps: &[Value],
    games: &[playnite::Game],
) -> bool {
    let mut stores: HashSet<_> = apps
        .iter()
        .filter(|app| !library::synced_by(app, "playnite"))
        .filter_map(|app| steam::library_id(app).or_else(|| saved_tile_steam(document, app)))
        .collect();
    let tiles: HashSet<_> = apps.iter().filter_map(unlinked_tile).collect();
    if !tiles.is_empty() {
        // Several GUIDs may refer to a single manual tile.
        stores.extend(games.iter().filter_map(|game| {
            let id = game.steam_id?;
            tiles
                .contains(&library::playnite_dismissed_key(&game.id))
                .then_some(id)
        }));
    }
    let mut changed = false;
    for game in games {
        let Some(id) = game.steam_id else { continue };
        let key = library::playnite_dismissed_key(&game.id);
        let saved = saved_steam(document, &key);
        if saved != Some(id) && (stores.contains(&id) || saved.is_some()) {
            document[LINKS][key] = json!(id);
            changed = true;
        }
    }
    changed
}

fn unlinked_tile(app: &Value) -> Option<String> {
    let id = app["playnite-id"].as_str().filter(|id| !id.is_empty())?;
    app["playnite-steam-id"]
        .as_str()
        .is_none_or(str::is_empty)
        .then(|| library::playnite_dismissed_key(id))
}

pub(crate) fn saved_tile_steam(document: &Value, app: &Value) -> Option<u32> {
    saved_steam(document, &unlinked_tile(app)?)
}

fn saved_steam(document: &Value, key: &str) -> Option<u32> {
    u32::try_from(document[LINKS][key].as_u64()?).ok()
}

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

// Older profiles contain a single string. A Steam app may acquire more
// than one Playnite GUID across exports. Keep every exact link until Restore.
fn steam_aliases(value: &Value) -> impl Iterator<Item = &str> {
    value.as_str().into_iter().chain(
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str),
    )
}

fn include_steam_aliases(document: &Value, keys: &mut Vec<String>) {
    if let Some(aliases) = document[STEAM].as_object() {
        let extra: Vec<_> = keys
            .iter()
            .filter_map(|key| aliases.get(key))
            .flat_map(steam_aliases)
            .map(str::to_owned)
            .collect();
        keys.extend(extra);
    }
}

/// Include existing Playnite tiles saved before the connector exported store
/// IDs. Leave those tiles untouched, including any edits and launch settings.
pub(crate) fn steam_exclusions(document: &Value, apps: &[Value]) -> Vec<String> {
    let mut keys = dismissed(document);
    // A deletion always blocks the game. A legacy tile blocks only a new
    // import, and only while its command or Playnite GUID can still launch.
    let mut pending: HashMap<_, _> = apps
        .iter()
        .filter_map(|app| Some((unlinked_tile(app)?, Some(app))))
        .collect();
    pending.extend(
        unresolved(document, &keys)
            .into_iter()
            .map(|key| (key, None)),
    );
    if !pending.is_empty() {
        let native: HashSet<_> = apps.iter().filter_map(steam::game_of).collect();
        let mut resolve =
            |key: &str, tile: Option<&Value>, steam_id: Option<u32>, unavailable: bool| {
                let Some(id) = saved_steam(document, key).or(steam_id) else {
                    return;
                };
                if tile.is_some_and(|app| {
                    native.contains(&id)
                        || (unavailable && app["cmd"].as_str().unwrap_or("").trim().is_empty())
                }) {
                    return;
                }
                keys.push(format!("steam:{id}"));
            };
        let complete = crate::playnite::with_complete_games(|games| {
            for game in games {
                let key = library::playnite_dismissed_key(&game.id);
                if let Some(tile) = pending.remove(&key) {
                    resolve(&key, tile, game.steam_id, !game.installed);
                }
            }
        })
        .is_some();
        // Only a complete export proves an omitted GUID is unavailable.
        for (key, tile) in pending {
            resolve(&key, tile, None, complete);
        }
    }
    include_steam_aliases(document, &mut keys);
    keys
}

/// A saved Playnite-only removal from an older profile has no store identity.
/// Recover it by the same Playnite GUID on the next complete export.
fn backfill(document: &mut Value, keys: &[String], games: &[playnite::Game]) -> bool {
    let mut changed = false;
    let missing = unresolved(document, keys);
    if !missing.is_empty() {
        for game in games {
            let key = library::playnite_dismissed_key(&game.id);
            if !missing.contains(key.as_str()) {
                continue;
            }
            if let Some(id) = game.steam_id {
                document[LINKS][&key] = json!(id);
                document[STEAM][key] = json!(format!("steam:{id}"));
            } else if epic_plugin(game) && !game.name.is_empty() {
                document[EPIC][key] = json!({"title":library::name_key(&game.name)});
            } else {
                continue;
            }
            changed = true;
        }
    }

    let links = games
        .iter()
        .filter_map(|game| Some((game.steam_id?, library::playnite_dismissed_key(&game.id))));
    link_removals(document, keys, links) || changed
}

/// The same link can be learned before or after a removal. Keep every
/// exact GUID until Restore, independent of catalogue order.
fn link_removals(
    document: &mut Value,
    keys: &[String],
    links: impl Iterator<Item = (u32, String)>,
) -> bool {
    let mut changed = false;
    let mut removed: HashMap<u32, Vec<&String>> = HashMap::new();
    for key in keys {
        for alias in std::iter::once(key.as_str()).chain(steam_aliases(&document[STEAM][key])) {
            if let Some(id) = alias.strip_prefix("steam:").and_then(|id| id.parse().ok()) {
                removed.entry(id).or_default().push(key);
            }
        }
    }
    if removed.is_empty() {
        return changed;
    }
    for (id, key) in links {
        let Some(owners) = removed.get(&id) else {
            continue;
        };
        for &owner in owners {
            if owner == &key || steam_aliases(&document[STEAM][owner]).any(|alias| alias == key) {
                continue;
            }
            // A later Restore still needs this exact store identity.
            document[LINKS][&key] = json!(id);
            let links = &mut document[STEAM][owner];
            if let Some(list) = links.as_array_mut() {
                list.push(json!(key));
            } else if let Some(previous) = links.as_str() {
                *links = json!([previous, key]);
            } else {
                *links = json!(key);
            }
            changed = true;
        }
    }
    changed
}

fn epic_plugin(game: &playnite::Game) -> bool {
    library::Source::of_playnite_plugin(&game.plugin_name) == Some(library::Source::Epic)
}

/// Only an unambiguous title from a supplemental import can supply a
/// missing Epic ID. A second tile with the same title rules that out.
fn supplemental_epic_ids(document: &Value) -> HashMap<String, Option<String>> {
    let mut titles = HashMap::new();
    for app in document["apps"].as_array().into_iter().flatten() {
        let Some(title) = library::launcher_epic_title(app) else {
            continue;
        };
        let id = app["launcher-id"].as_str().filter(|id| {
            !id.is_empty()
                && library::synced_by(app, "launcher")
                && app.get(library::PLAYNITE_FILL).is_some()
        });
        titles
            .entry(title)
            .and_modify(|owner| *owner = None)
            .or_insert_with(|| id.map(str::to_owned));
    }
    titles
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
    if !keys
        .iter()
        .any(|k| k.starts_with("epic:") || document[EPIC][k].is_object())
    {
        return (keys, changed);
    }
    let titles = playnite::installed_epic_titles(games);
    let mut imports = None;
    let mut extra = vec![];
    for key in &keys {
        let alias = &document[EPIC][key];
        if key.starts_with("playnite:") {
            // A complete export may arrive after an explicit store import.
            // That marker records a unique native title at import time. Use
            // it only to establish a missing link, never to replace one.
            if let Some(id) = alias["id"].as_str() {
                extra.push(library::dismissed_key(library::Source::Epic, id));
            } else if complete
                && let Some(title) = alias["title"].as_str()
                && let Some([game]) = titles.get(title).map(Vec::as_slice)
                && library::playnite_dismissed_key(&game.id) == *key
                && let Some(Some(id)) = imports
                    .get_or_insert_with(|| supplemental_epic_ids(document))
                    .get(title)
            {
                extra.push(library::dismissed_key(library::Source::Epic, id));
                document[EPIC][key]["id"] = json!(id);
                changed = true;
            }
        } else if key.starts_with("epic:") {
            if let Some(id) = alias["playnite"].as_str() {
                extra.push(id.to_owned());
            } else if let Some(matches) =
                alias["title"].as_str().and_then(|title| titles.get(title))
            {
                if !complete {
                    extra.extend(
                        matches
                            .iter()
                            .map(|game| library::playnite_dismissed_key(&game.id)),
                    );
                } else if let [game] = matches.as_slice() {
                    let id = library::playnite_dismissed_key(&game.id);
                    document[EPIC][key]["playnite"] = json!(id);
                    extra.push(id);
                    changed = true;
                }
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
            for (name, owner) in playnite::installed_epic_titles(catalog) {
                if let ([game], Some(Some(id))) = (owner.as_slice(), titles.get(&name))
                    && ids.contains(&library::playnite_dismissed_key(&game.id))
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
                || steam_aliases(&document[STEAM][key]).any(|id| selected.contains(id))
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
            if let Some(id) = app["playnite-steam-id"]
                .as_str()
                .and_then(|id| id.parse::<u32>().ok())
                .or_else(|| saved_steam(document, &key))
            {
                document[LINKS][&key] = json!(id);
                document[STEAM][key] = json!(format!("steam:{id}"));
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
        if let Some(links) = document[LINKS].as_object() {
            let remembered: Vec<_> = links
                .keys()
                .filter_map(|key| Some((saved_steam(document, key)?, key.clone())))
                .collect();
            link_removals(document, &list[before..], remembered.into_iter());
        }
        document[library::DISMISSED] = json!(list);
    }
}
