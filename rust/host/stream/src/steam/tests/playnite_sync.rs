//! Steam manifests alongside an active Playnite library.
use super::*;

/// An installed Family Sharing game. The last owner differs from the local user.
fn installed_manifest(root: &Path, id: u32) {
    let dir = root.join("steamapps");
    std::fs::create_dir_all(dir.join(format!("common/Game{id}"))).unwrap();
    std::fs::write(dir.join(format!("appmanifest_{id}.acf")),
        format!(r#""AppState" {{ "appid" "{id}" "name" "Game {id}" "installdir" "Game{id}" "StateFlags" "4" "LastOwner" "76561198000000002" }}"#)).unwrap();
}

#[test]
fn sync_now_beside_playnite_imports_shared_installs_once_in_either_order() {
    use butterpollo_session::playnite::{self, Artwork};
    for steam_first in [true, false] {
        let f = Fixture::new();
        let root = f.host.directory.join("Steam");
        installed_manifest(&root, 21690);
        let mut discovery = steam::discover_checked(&[root]);
        assert_eq!(discovery.games.len(), 1);
        discovery.games[0].portrait_path = Some(portrait(&f));
        let settings = Settings::from_config(&Config::default());
        let steam_pass = || {
            sync_beside(&f.host, &settings, &discovery, true, Sync::Now)
                .unwrap()
                .changed
        };
        let playnite::Message::Games(games) = playnite::parse(
            r#"{"type":"games","payload":[{"id":"11111111-1111-4111-8111-111111111111","name":"My renamed game","pluginName":"Steam Library","gameId":"21690"}]}"#,
        ) else {
            panic!()
        };
        let mut playnite = playnite::Settings::from_config(&Config::default());
        playnite.fullscreen_entry = Some(false);
        let export = |game: &playnite::Game, complete| {
            crate::playnite::apply_catalog(
                &f.host,
                &mut [game.clone()],
                complete,
                &playnite,
                &Artwork::new(),
            )
            .unwrap()
        };
        let original = format!("playnite:{}", games[0].id);
        let mut no_id = games[0].clone();
        no_id.steam_id = None;
        let before = f.host.apps.read().unwrap().len();
        if steam_first {
            assert!(steam_pass());
            let mut expected = f.host.app_document.read().unwrap().clone();
            expected["playnite-steam-ids"][&original] = json!(21690);
            assert!(export(&games[0], true));
            assert_eq!(*f.host.app_document.read().unwrap(), expected);
        } else {
            assert!(export(&games[0], true));
        }
        let stable = |count| {
            let saved = std::fs::read(&f.host.apps_path).unwrap();
            *f.host.app_document.write().unwrap() = serde_json::from_slice(&saved).unwrap();
            for complete in [false, true] {
                assert!(!export(&no_id, complete));
                for enabled in [false, true] {
                    assert!(
                        !sync_beside(&f.host, &settings, &discovery, enabled, Sync::Automatic)
                            .unwrap()
                            .changed
                    );
                }
                assert!(!steam_pass());
                assert_eq!(f.host.apps.read().unwrap().len(), count);
                assert_eq!(std::fs::read(&f.host.apps_path).unwrap(), saved);
            }
            assert!(!export(&games[0], true));
        };
        stable(before + 1);
        update_library(&f.host, |apps, doc| {
            let removed = apps.pop().unwrap();
            crate::library::dismiss(doc, &[removed]);
            true
        })
        .unwrap();
        // A retry without the ID must not re-add either kind of removal.
        stable(before);
        let mut expected = f.host.app_document.read().unwrap().clone();
        let steam = "steam:21690";
        let aliases = "playnite-dismissed-steam";
        let mut reimported = games.clone();
        reimported[0].id = "22222222-2222-4222-8222-222222222222".into();
        let second = format!("playnite:{}", reimported[0].id);
        assert!(export(&reimported[0], true));
        expected["playnite-steam-ids"][&second] = json!(21690);
        if steam_first {
            expected[aliases][steam] = json!([original, second]);
        } else {
            expected[aliases][&original] = json!([steam, second]);
        }
        assert_eq!(*f.host.app_document.read().unwrap(), expected);
        let saved = std::fs::read(&f.host.apps_path).unwrap();
        let mut missing_id = reimported.clone();
        missing_id[0].steam_id = None;
        for _ in 0..2 {
            assert!(!export(&missing_id[0], false));
            assert!(!export(&reimported[0], true));
            assert!(!export(&games[0], true));
            assert!(!steam_pass());
            assert_eq!(std::fs::read(&f.host.apps_path).unwrap(), saved);
        }
        assert_eq!(
            crate::library::restore(
                &f.host,
                Some(&[if steam_first { original } else { steam.into() }])
            )
            .unwrap()["restored"],
            1
        );
        assert!(steam_pass());
        stable(before + 1);
        assert!(!export(&missing_id[0], true));
    }
}

#[test]
fn sync_now_beside_playnite_obeys_limits_exclusions_dismissals_and_edits() {
    let f = Fixture::new();
    let root = f.host.directory.join("Steam");
    let user = root.join("userdata/1/config");
    std::fs::create_dir_all(&user).unwrap();
    let mut history = String::new();
    for id in 1..=7 {
        installed_manifest(&root, id);
        history.push_str(&format!(r#""{id}" {{ "LastPlayed" "{id}" }} "#));
    }
    std::fs::write(user.join("localconfig.vdf"), format!(r#""UserLocalConfigStore" {{ "Software" {{ "Valve" {{ "Steam" {{ "apps" {{ {history} }} }} }} }} }}"#)).unwrap();
    let mut discovery = steam::discover_checked(&[root]);
    assert_eq!(discovery.games.len(), 7);
    let cover = portrait(&f);
    for game in &mut discovery.games {
        game.portrait_path = Some(cover.clone());
    }
    let settings = Settings::from_config(&Config::parse("steam_sync_all_installed=false\nsteam_recent_games=5\nsteam_recent_max_age_days=0\nsteam_exclude_games=7").unwrap());
    update_library(&f.host, |apps, doc| {
        apps.push(json!({"name":"My command","steam-id":"5","cmd":"custom","synced-by":"steam"}));
        apps.push(json!({"name":"My game","cmd":"steam://run/4"}));
        apps.push(json!({"name":"My import","launcher-source":"steam","launcher-id":"3"}));
        doc["launcher-dismissed"] = json!(["steam:6"]);
        true
    })
    .unwrap();
    let before = f.host.app_document.read().unwrap()["apps"]
        .as_array()
        .unwrap()
        .clone();
    let pass = || {
        sync_beside(&f.host, &settings, &discovery, true, Sync::Now)
            .unwrap()
            .changed
    };
    assert!(pass());
    assert!(!pass());
    let saved = f.host.app_document.read().unwrap();
    let apps = saved["apps"].as_array().unwrap();
    assert_eq!(apps.len(), before.len() + 1);
    assert_eq!(apps[..before.len()], before);
    assert_eq!(apps.last().unwrap()["steam-id"], "2");
}

#[test]
fn sync_now_beside_playnite_prunes_only_a_stopped_game_on_a_read_drive() {
    let f = Fixture::new();
    let desktop = f.host.apps.read().unwrap()[0].clone();
    let root = f.host.directory.join("Steam");
    let other = f.host.directory.join("Other");
    std::fs::create_dir_all(other.join("steamapps")).unwrap();
    installed_manifest(&root, 570);
    let mut discovery = steam::discover_checked(std::slice::from_ref(&root));
    discovery.games[0].portrait_path = Some(portrait(&f));
    let settings = Settings::from_config(&Config::default());
    let pass = |discovery: &steam::Discovery| {
        sync_beside(&f.host, &settings, discovery, true, Sync::Now)
            .unwrap()
            .changed
    };
    assert!(pass(&discovery));
    let id = f.host.apps.read().unwrap().last().unwrap().id();
    assert!(!pass(&steam::discover_checked(&[])));
    assert!(!pass(&steam::discover_checked(&[other])));
    std::fs::rename(root.join("steamapps"), root.join("offline")).unwrap();
    assert!(!pass(&steam::discover_checked(std::slice::from_ref(&root))));
    std::fs::create_dir_all(root.join("steamapps")).unwrap();
    let clean = steam::discover_checked(&[root]);
    assert!(clean.games.is_empty() && !clean.incomplete);
    let mut running =
        crate::process::RunningApp::with_environment(&desktop, Default::default()).unwrap();
    running.id = id;
    *f.host.current_app.lock().unwrap() = Some(running);
    assert!(!pass(&clean));
    f.host.current_app.lock().unwrap().take();
    assert!(pass(&clean));
    assert!(!pass(&clean));
}

#[test]
fn older_steam_exports_need_a_unique_manifest_directory() {
    use butterpollo_session::playnite;
    let f = Fixture::new();
    let root = f.host.directory.join("Steam");
    installed_manifest(&root, 570);
    installed_manifest(&root, 730);
    let common = root.join("steamapps/common/Game570");
    let mut games = [playnite::Game {
        name: "Renamed".into(),
        plugin_name: "Steam Library".into(),
        install_dir: common.to_string_lossy().into(),
        ..Default::default()
    }];
    let discover = || steam::discover_checked(std::slice::from_ref(&root));
    playnite::identify_steam(&mut games, discover);
    assert_eq!(games[0].steam_id, Some(570));
    games[0].steam_id = None;
    std::fs::write(
        root.join("steamapps/appmanifest_730.acf"),
        r#""AppState" { "appid" "730" "name" "Game 730" "installdir" "Game570" }"#,
    )
    .unwrap();
    playnite::identify_steam(&mut games, discover);
    assert_eq!(games[0].steam_id, None);
}

#[test]
fn late_alias_steam_replacement_preserves_a_working_launch_after_exit() {
    use butterpollo_session::playnite::{self, Artwork};
    for edit in [
        json!({"name":"My title"}),
        json!({"image-path":"mine.png"}),
        json!({"cmd":"mine.exe"}),
    ] {
        for running in [false, true] {
            let f = Fixture::new();
            let host = &f.host;
            let root = host.directory.join("Steam");
            installed_manifest(&root, 21690);
            let mut discovery = steam::discover_checked(&[root]);
            discovery.games[0].portrait_path = Some(portrait(&f));
            let desktop = host.apps.read().unwrap()[0].clone();
            let before = host.apps.read().unwrap().len();
            let sync = |active| {
                sync_beside(
                    host,
                    &Settings::from_config(&Config::default()),
                    &discovery,
                    active,
                    Sync::Now,
                )
                .unwrap()
                .changed
            };
            assert!(sync(true));
            let mut manual =
                json!({"name":"Old","cmd":"","playnite-id":"old","playnite-managed":"manual"});
            manual
                .as_object_mut()
                .unwrap()
                .extend(edit.as_object().unwrap().clone());
            update_library(host, |apps, doc| {
                if running {
                    manual["playnite-steam-id"] = json!("21690");
                } else {
                    doc["playnite-steam-ids"] = json!({"playnite:old":21690});
                }
                apps.push(manual);
                true
            })
            .unwrap();
            let mut manual = host.app_document.read().unwrap()["apps"][before + 1].clone();
            let mut settings = playnite::Settings::from_config(&Config::default());
            settings.fullscreen_entry = Some(false);
            let export = |ids: &[&str], complete| {
                let mut games: Vec<_> = ids
                    .iter()
                    .map(|id| playnite::Game {
                        id: (*id).into(),
                        name: "Other name".into(),
                        steam_id: Some(21690),
                        installed: true,
                        ..Default::default()
                    })
                    .collect();
                crate::playnite::apply_catalog(
                    host,
                    &mut games,
                    complete,
                    &settings,
                    &Artwork::new(),
                )
                .unwrap()
            };
            let native_stays = || {
                let apps = host.apps.read().unwrap();
                assert_eq!(apps.len(), before + 2);
                assert_eq!(apps[before].cmd, steam::launch_command(21690));
                assert_eq!(apps[before + 1].extra["playnite-id"], "old");
            };
            export(&["new"], false);
            native_stays();
            if running {
                let mut current =
                    crate::process::RunningApp::with_environment(&desktop, Default::default())
                        .unwrap();
                current.id = host.apps.read().unwrap()[before].id();
                *host.current_app.lock().unwrap() = Some(current);
                export(&["new"], true);
                native_stays();
                host.current_app.lock().unwrap().take();
            }
            if edit.get("cmd").is_none() {
                for ids in [&[][..], &["new", "ambiguous"]] {
                    export(ids, true);
                    native_stays();
                    // A normal Steam pass has no proof either GUID can launch.
                    sync(false);
                    native_stays();
                }
                manual["playnite-id"] = json!("new");
            }
            export(&["new"], true);
            for active in [false, true] {
                assert!(!sync(active));
                assert!(!export(&["new"], true));
                let apps = host.apps.read().unwrap();
                assert_eq!(apps.len(), before + 1);
                let app = &apps[before];
                if app.cmd.trim().is_empty() {
                    assert_eq!(app.extra["playnite-id"], "new", "{edit}");
                } else {
                    assert_eq!(app.cmd, "mine.exe");
                }
                assert_eq!(host.app_document.read().unwrap()["apps"][before], manual);
            }
        }
    }
}

#[test]
fn late_alias_toggle_preserves_external_edits_before_refresh_or_deduplication() {
    let f = Fixture::new();
    let root = f.host.directory.join("Steam");
    installed_manifest(&root, 570);
    let discovery = steam::discover_checked(&[root]);
    let settings = Settings::from_config(&Config::default());
    let selected = [&discovery.games[0]];
    let mut imported = vec![];
    assert!(steam::add_missing(
        &mut imported,
        &selected,
        &settings,
        &Default::default(),
        &[]
    ));
    // A provider rename moves the baseline, so a second refresh still
    // owns the unedited tile.
    let mut renamed = discovery.games[0].clone();
    renamed.name = "Store rename".into();
    let mut untouched = imported.clone();
    for changed in [true, false] {
        assert_eq!(
            steam::reconcile_checked(
                &mut untouched,
                &[&renamed],
                &settings,
                &Default::default(),
                &[],
                &discovery
            ),
            changed
        );
        assert_eq!(untouched[0]["name"], renamed.name);
        assert_eq!(untouched[0]["synced-by"], "steam");
    }
    let mut uninstalled = discovery.clone();
    uninstalled.games.clear();
    assert!(uninstalled.allows_removal(&imported[0], Some(570)));
    let mut epic = butterpollo_session::library::epic(include_bytes!(
        "../../../../../core/session/src/library/fixtures/epic.item"
    ))
    .unwrap()
    .unwrap();
    epic.cover = None;
    for store in ["steam", "launcher"] {
        let sync = |apps: &mut Vec<Value>, active: bool, installed: bool| {
            use butterpollo_session::library;
            if store == "steam" {
                let scan = if installed { &discovery } else { &uninstalled };
                let games: &[&steam::Game] = if installed { &selected } else { &[] };
                return if active {
                    steam::prune_uninstalled(apps, scan)
                        | steam::add_missing(apps, games, &settings, &Default::default(), &[])
                } else {
                    steam::reconcile_checked(apps, games, &settings, &Default::default(), &[], scan)
                };
            }
            let games = if installed {
                std::slice::from_ref(&epic)
            } else {
                &[]
            };
            let read = [library::Source::Epic];
            if active {
                library::reconcile_with_playnite(
                    apps,
                    games,
                    &Default::default(),
                    &read,
                    &[],
                    false,
                )
            } else {
                library::reconcile(apps, games, &Default::default(), &read, &[])
            }
            .changed()
        };
        let mut tiles = if store == "steam" {
            imported.clone()
        } else {
            vec![]
        };
        sync(&mut tiles, true, true);
        assert_eq!(tiles.len(), 1);
        let mut removed = tiles.clone();
        assert!(sync(&mut removed, false, false));
        assert!(removed.is_empty(), "{store} uninstall");
        for edit in [
            json!({"name":"My edit"}),
            json!({"cmd":"custom.exe"}),
            json!({"image-path":"user.png","steam-artwork-client-path":"old.png","playnite-cover":"old.png"}),
            json!({"image-path":"mine.png"}),
        ] {
            for duplicate in [true, false] {
                let mut apps = tiles.clone();
                apps[0]
                    .as_object_mut()
                    .unwrap()
                    .extend(edit.as_object().unwrap().clone());
                if duplicate {
                    apps.push(if store == "steam" {
                        json!({"playnite-id":"P","playnite-steam-id":"570","name":"P"})
                    } else {
                        json!({"playnite-id":"P","playnite-plugin-name":"Epic","name":epic.name})
                    });
                }
                check_store_handover(apps, store, &sync);
            }
        }
    }
}

fn check_store_handover(
    mut apps: Vec<Value>,
    store: &str,
    sync: &impl Fn(&mut Vec<Value>, bool, bool) -> bool,
) {
    use butterpollo_session::{
        library,
        playnite::{self, Artwork, SyncMode},
    };
    let steam = store == "steam";
    let game = playnite::Game {
        id: "original".into(),
        name: apps[0]["launcher-name"]
            .as_str()
            .unwrap_or("Different")
            .into(),
        installed: true,
        steam_id: steam.then_some(570),
        plugin_name: if steam { "Steam" } else { "Epic" }.into(),
        ..Default::default()
    };
    let mut dismissed = library::dismissal_keys(&apps[0]);
    dismissed.push("playnite:original".into());
    let export = |apps: &mut Vec<Value>, id: &str, mode| {
        let mut game = game.clone();
        game.id = id.into();
        playnite::reconcile(
            apps,
            &[game],
            &playnite::Settings::from_config(&Default::default()),
            0,
            &Artwork::new(),
            mode,
            &dismissed,
        )
    };
    let original = apps.clone();
    export(&mut apps, "original", SyncMode::AddOnly);
    export(&mut apps, "replacement", SyncMode::Full);
    assert_eq!(apps, original);
    assert!(!sync(&mut apps, true, false));
    let mut expected = original.clone();
    library::hand_over(&mut expected[0], store);
    for installed in [false, true] {
        let mut apps = original.clone();
        assert!(
            sync(&mut apps, false, installed),
            "{store} installed={installed}"
        );
        assert_eq!(apps, expected);
        for active in [true, false, true] {
            for present in [true, false] {
                assert!(!sync(&mut apps, active, present));
                assert_eq!(apps, expected);
            }
        }
    }
}

#[test]
fn late_alias_install_state_needs_a_complete_scan_to_report_an_absence() {
    use butterpollo_session::native::{self, Scan};
    let f = Fixture::new();
    let root = f.host.directory.join("Steam");
    installed_manifest(&root, 21690);
    installed_manifest(&root, 570);
    let roots = std::slice::from_ref(&root);
    let scan =
        |roots: &[PathBuf]| Scan::default().with_steam(&steam::discover_checked_with(roots, true));
    let tile = serde_json::from_value(
        json!({"name":"Legacy","playnite-id":"P","playnite-steam-id":"21690"}),
    )
    .unwrap();
    assert_eq!(native::installed(&tile, &scan(roots)), Some(true));
    let file = root.join("steamapps/appmanifest_21690.acf");
    std::fs::write(&file, "").unwrap();
    let partial = scan(roots);
    assert_eq!(partial.installed("steam:570"), Some(true));
    assert_eq!(native::installed(&tile, &partial), None);
    assert_eq!(native::installed(&tile, &scan(&[])), None);
    std::fs::remove_file(file).unwrap();
    assert_eq!(native::installed(&tile, &scan(roots)), Some(false));
}

#[test]
fn late_alias_a_clean_other_drive_does_not_prove_a_steam_uninstall() {
    use butterpollo_session::native::{self, Scan};
    let f = Fixture::new();
    let root = f.host.directory.join("Steam");
    let other = f.host.directory.join("Other");
    installed_manifest(&other, 570);
    let manifest = root.join("steamapps/appmanifest_21690.acf");
    for (field, path) in [
        ("steam-install-dir", root.join("steamapps/common/Game21690")),
        ("steam-library-path", root.clone()),
    ] {
        let tile = json!({"name":"Original","steam-id":"21690",field:path});
        let app = serde_json::from_value(tile.clone()).unwrap();
        let check = |drive: &PathBuf, expected: Option<bool>| {
            let discovery = steam::discover_checked_with(std::slice::from_ref(drive), true);
            let scan = Scan::default().with_steam(&discovery);
            assert_eq!(
                discovery.allows_removal(&tile, Some(21690)),
                expected.is_some()
            );
            assert_eq!(native::installed(&app, &scan), expected);
            assert_eq!(
                native::library(std::slice::from_ref(&app), Some(&scan), None).games[0].installed,
                expected
            );
        };
        installed_manifest(&root, 21690);
        check(&root, Some(true));
        check(&other, None);
        std::fs::remove_file(&manifest).unwrap();
        check(&root, Some(false));
    }
}
