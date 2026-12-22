//! A game's `update` in `GET /library`, and `POST /library/update`.
use super::*;
use butterpollo_stream::game_updates::fake;
use rubylight_native_api::library::{GameUpdate, UpdateReply, UpdateState};

const DOTA: &str = "22222222-2222-4222-8222-222222222222";

fn with_games(perm: u32) -> Setup {
    let s = Setup::with(perm);
    *s.host().apps.write().unwrap() = [
        json!({"name": "Desktop", "uuid": "11111111-1111-4111-8111-111111111111"}),
        json!({"name": "Dota 2", "uuid": DOTA, "steam-id": "570"}),
    ]
    .into_iter()
    .map(|app| serde_json::from_value(app).unwrap())
    .collect();
    library::seed(s.host(), Scan::new(["steam:570".to_owned()]));
    s
}
fn seed(s: &Setup, state: UpdateState) -> GameUpdate {
    let update = GameUpdate {
        state,
        bytes_total: Some(12_000_000_000),
        bytes_done: Some(0),
    };
    fake::seed(s.host(), [(570, update)].into());
    update
}
async fn ask(s: &Setup, body: &str) -> Reply {
    send(
        &s.f,
        true,
        &s.connection,
        "POST",
        &format!("{PREFIX}/library/update"),
        Some("application/json"),
        body.as_bytes().to_vec(),
    )
    .await
}
fn body(install_id: &str) -> String {
    json!({"install_id": install_id}).to_string()
}

#[tokio::test]
async fn the_library_says_which_game_has_an_update_and_keeps_its_revision() {
    let s = with_games(LIST);
    let before: Library = serde_json::from_slice(&s.get("/library").await.body).unwrap();
    assert!(before.games.iter().all(|game| game.update.is_none()));
    let update = seed(&s, UpdateState::Waiting);
    let reply = s.get("/library").await;
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
    let after: Library = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!(
        after.games.iter().map(|g| g.update).collect::<Vec<_>>(),
        [None, Some(update)]
    );
    assert_eq!(after.revision, before.revision);
}

#[tokio::test]
async fn an_update_is_asked_for_once_it_waits_and_not_while_it_runs() {
    let s = with_games(LIST | LAUNCH);
    // Up to date: nothing to ask for.
    let reply = ask(&s, &body(DOTA)).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
    let answer: UpdateReply = serde_json::from_slice(&reply.body).unwrap();
    assert_eq!((answer.asked, answer.update), (false, None));
    for (state, asked) in [
        (UpdateState::Updating, false),
        (UpdateState::Waiting, true),
        (UpdateState::Paused, true),
    ] {
        let update = seed(&s, state);
        let opened = fake::opened(s.host()).len();
        let answer: UpdateReply = serde_json::from_slice(&ask(&s, &body(DOTA)).await.body).unwrap();
        assert_eq!((answer.asked, answer.update), (asked, Some(update)));
        assert_eq!(fake::opened(s.host()).len(), opened + usize::from(asked));
    }
    assert_eq!(
        fake::opened(s.host()),
        ["steam://install/570", "steam://install/570"]
    );
    assert!(s.host().current_app.lock().unwrap().is_none());
}

#[tokio::test]
async fn an_update_needs_launch_a_known_steam_game_and_an_idle_pc() {
    let viewer = with_games(LIST | VIEW_BIT);
    seed(&viewer, UpdateState::Waiting);
    ask(&viewer, &body(DOTA))
        .await
        .assert_error(403, "permission_required");

    let s = with_games(ALL);
    seed(&s, UpdateState::Waiting);
    for bad in [
        "",
        "{}",
        r#"{"install_id":1}"#,
        r#"{"install_id":"a","now":true}"#,
    ] {
        ask(&s, bad).await.assert_error(400, "invalid_request");
    }
    ask(&s, &body("33333333-3333-4333-8333-333333333333"))
        .await
        .assert_error(404, "not_found");
    // The desktop is no store's.
    let reply = ask(&s, &body("11111111-1111-4111-8111-111111111111")).await;
    reply.assert_error(ErrorCode::UpdateUnavailable.status(), "update_unavailable");
    // A game that runs keeps the screen.
    let app = s.host().apps.read().unwrap()[0].clone();
    *s.host().current_app.lock().unwrap() = Some(
        butterpollo_stream::process::RunningApp::with_environment(&app, Default::default())
            .unwrap(),
    );
    ask(&s, &body(DOTA))
        .await
        .assert_error(ErrorCode::HostInUse.status(), "host_in_use");
    s.host().stop_app(butterpollo_stream::state::AppStop::Test);
    // Uninstalled since: there is nothing to update.
    library::seed(s.host(), Scan::new([]));
    ask(&s, &body(DOTA))
        .await
        .assert_error(ErrorCode::UpdateUnavailable.status(), "update_unavailable");
    assert!(fake::opened(s.host()).is_empty());
}
