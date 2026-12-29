//! `GET /api/native/v1/session/launch-monitors`: who is told of the PC's monitors before a launch,
//! how they are listed, and which apps stream something else than a monitor.
use super::*;
use butterpollo_input_policy::input::KEYBOARD_PERMISSION;
use butterpollo_media_policy::launch_monitor::Shown;
use butterpollo_stream::stream::reconnect_harness::Fixture as ReconnectFixture;
use rubylight_native_api::{
    feature,
    launch_monitor::{LaunchDisplay, LaunchMonitors},
};

const PATH: &str = "/session/launch-monitors";
/// What a device needs to choose the monitor its stream starts on.
const CHOOSES: u32 = LIST | LAUNCH | KEYBOARD_PERMISSION;

fn shown(id: &str, name: &str, friendly_name: &str) -> Shown {
    Shown {
        id: id.into(),
        name: name.into(),
        friendly_name: friendly_name.into(),
        width: 1920,
        height: 1080,
        refresh_millihz: 60_000,
        ..Default::default()
    }
}

/// A PC that streams its monitors: a 4K one at 120 Hz it starts on, and an older one beside it.
fn with_monitors(perm: u32) -> (Setup, Arc<ReconnectFixture>) {
    let setup = Setup::with(perm);
    let fixture = Arc::new(ReconnectFixture::default());
    *fixture.launch_monitors.lock().unwrap() = vec![
        shown("mon-b", r"\\.\DISPLAY2", ""),
        Shown {
            width: 3840,
            height: 2160,
            refresh_millihz: 119_880,
            primary: true,
            ..shown("mon-a", r"\\.\DISPLAY1", "Living Room TV")
        },
    ];
    setup.f.host.set_reconnect_fixture(fixture.clone());
    setting(&setup, "virtual_display_mode", "disabled");
    (setup, fixture)
}

fn setting(s: &Setup, key: &str, value: &str) {
    s.host()
        .config
        .write()
        .unwrap()
        .values
        .insert(key.into(), value.into());
}

async fn listed(s: &Setup) -> LaunchMonitors {
    let reply = s.get(PATH).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
    serde_json::from_slice(&reply.body).unwrap()
}

async fn advertised(s: &Setup) -> bool {
    let reply = s.get("/capabilities").await;
    let capabilities: Capabilities = serde_json::from_slice(&reply.body).unwrap();
    capabilities
        .features
        .iter()
        .any(|f| f == feature::LAUNCH_MONITOR)
}

#[tokio::test]
async fn the_monitors_are_listed_before_a_launch_with_their_names_sizes_and_rates() {
    let (s, _) = with_monitors(CHOOSES);
    assert!(advertised(&s).await);
    let list = listed(&s).await;
    let seen: Vec<_> = list
        .monitors
        .iter()
        .map(|m| (m.index, m.id.as_str(), m.friendly_name.as_str(), m.primary))
        .collect();
    assert_eq!(
        seen,
        [
            (1, "mon-a", "Living Room TV", true),
            (2, "mon-b", "", false)
        ]
    );
    let first = &list.monitors[0];
    assert_eq!(
        (first.width, first.height, first.refresh_millihz),
        (3840, 2160, 119_880)
    );
    assert_eq!(first.name, r"\\.\DISPLAY1");
    assert_eq!(list.display, LaunchDisplay::Monitor);
    assert!(list.apps.is_empty(), "{:?}", list.apps);
    // Reading the list starts and prepares nothing.
    assert_eq!(s.state(), SessionState::Idle);
    assert_eq!(s.displays(), 0);
}

#[tokio::test]
async fn only_a_device_that_may_launch_and_press_keys_is_told_of_the_monitors() {
    for perm in [
        LIST,
        LIST | VIEW_BIT | KEYBOARD_PERMISSION,
        LIST | LAUNCH,
        ALL,
    ] {
        let (s, _) = with_monitors(perm);
        assert!(!advertised(&s).await, "{perm:#x}");
        s.get(PATH).await.assert_error(403, "permission_required");
    }
    // Someone let in by an invitation, whatever they were given.
    let (s, _) = with_monitors(CHOOSES | VIEW_BIT);
    assert!(advertised(&s).await);
    s.host().paired.write().unwrap().clients[0].extra.insert(
        butterpollo_session::invites::MARKER.into(),
        json!({"until": 32_503_680_000_u64, "permission": "view"}),
    );
    assert!(!advertised(&s).await);
    s.get(PATH).await.assert_error(403, "permission_required");
}

#[tokio::test]
async fn a_device_that_is_not_paired_learns_nothing_of_the_monitors() {
    let (s, _) = with_monitors(CHOOSES);
    let stranger = Connection {
        certificate: Some(unused_test_identity(s.host()).der.clone()),
        ..s.f.connection(true)
    };
    let reply = api(&s.f, &stranger, "GET", PATH).await;
    assert_eq!(reply.status, StatusCode::FORBIDDEN, "{}", reply.text());
    assert!(reply.text().contains("not_paired"));
    assert!(!reply.text().contains("mon-a"));
}

#[tokio::test]
async fn the_hosts_own_displays_are_left_out_and_keep_the_numbers_of_the_others() {
    let (s, fixture) = with_monitors(CHOOSES);
    *fixture.launch_monitors.lock().unwrap() = vec![
        shown("mon-c", r"\\.\DISPLAY10", "Projector"),
        Shown {
            own: true,
            ..shown("ours", r"\\.\DISPLAY2", "Rubylight")
        },
        shown("mon-a", r"\\.\DISPLAY1", "Living Room TV"),
        // The same picture on a second screen.
        shown("mon-a-2", r"\\.\DISPLAY1", "Capture box"),
    ];
    let list = listed(&s).await;
    let seen: Vec<_> = list
        .monitors
        .iter()
        .map(|m| (m.index, m.id.as_str()))
        .collect();
    // As Ctrl+Alt+Shift+F1, F2 and F3 count them during a stream.
    assert_eq!(seen, [(1, "mon-a"), (3, "mon-c")]);
}

#[tokio::test]
async fn a_pc_without_a_monitor_lists_none() {
    let (s, fixture) = with_monitors(CHOOSES);
    fixture.launch_monitors.lock().unwrap().clear();
    assert!(listed(&s).await.monitors.is_empty());
}

#[tokio::test]
async fn the_list_tells_what_a_launch_streams_without_a_choice() {
    let (s, _) = with_monitors(CHOOSES);
    setting(&s, "virtual_display_mode", "per_client");
    assert_eq!(listed(&s).await.display, LaunchDisplay::Virtual);
    // The device's own settings come before the PC's, as at the launch.
    s.host().paired.write().unwrap().clients[0]
        .extra
        .insert("virtual_display_mode".into(), "disabled".into());
    assert_eq!(listed(&s).await.display, LaunchDisplay::Monitor);
    // One window, and a desktop of the stream's own beside the person at the PC.
    setting(&s, "output_name", "window:game.exe");
    assert_eq!(listed(&s).await.display, LaunchDisplay::Fixed);
    setting(&s, "output_name", "");
    assert_eq!(listed(&s).await.display, LaunchDisplay::Monitor);
    setting(&s, "background_stream", "true");
    assert_eq!(listed(&s).await.display, LaunchDisplay::Fixed);
}

#[tokio::test]
async fn an_app_that_streams_another_display_than_the_rest_is_named() {
    let (s, _) = with_monitors(CHOOSES);
    let (id, others) = {
        let mut apps = s.host().apps.write().unwrap();
        apps[1]
            .extra
            .insert("virtual-display-mode".into(), "per_client".into());
        (apps[1].id(), apps.len() - 1)
    };
    let list = listed(&s).await;
    assert_eq!(list.display, LaunchDisplay::Monitor);
    assert_eq!(list.display_of(id), LaunchDisplay::Virtual);
    assert_eq!(list.apps.len(), 1, "of {others} others: {:?}", list.apps);
    // The other way round: a PC with virtual displays, and one app on its monitors.
    setting(&s, "virtual_display_mode", "per_client");
    s.host().apps.write().unwrap()[1]
        .extra
        .insert("virtual-display-mode".into(), "disabled".into());
    let list = listed(&s).await;
    assert_eq!(list.display, LaunchDisplay::Virtual);
    assert_eq!(list.display_of(id), LaunchDisplay::Monitor);
}
