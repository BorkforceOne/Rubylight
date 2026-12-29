//! Tests for the monitor a launch names: which output its display is prepared on, and which
//! launches take a display that was kept for a reconnect.
use super::super::test_support::retained_monitor;
use super::super::virtual_dd::select_virtual_mode;
use super::*;
use crate::state::test_support::Fixture;
use butterpollo_media_policy::launch_monitor::{Prepared as Named, Shown};
use rubylight_native_api::launch_monitor::LAUNCH_OPTION;
use rubylight_protocol::launch_warning::LAUNCH_MONITOR_UNAVAILABLE;

/// A host that streams its monitors, `monitors` of which are on.
fn host_with(monitors: &[&str]) -> (Fixture, Config) {
    let f = Fixture::new();
    f.host.set_reconnect_fixture(Default::default());
    on(&f, monitors);
    let mut config = f.host.config.read().unwrap().clone();
    for (key, value) in [
        ("virtual_display_mode", "disabled"),
        ("output_name", "usual"),
    ] {
        config.values.insert(key.into(), value.into());
    }
    (f, config)
}

/// The monitors that are on now.
fn on(f: &Fixture, monitors: &[&str]) {
    *f.host
        .reconnect_fixture()
        .unwrap()
        .launch_monitors
        .lock()
        .unwrap() = monitors
        .iter()
        .enumerate()
        .map(|(at, id)| Shown {
            id: (*id).into(),
            name: format!(r"\\.\DISPLAY{}", at + 1),
            ..Default::default()
        })
        .collect();
}

fn naming(f: &Fixture, monitor: Option<&str>) -> Launch {
    let mut launch = f.launch(f.client(u32::MAX), Role::Stream);
    if let Some(monitor) = monitor {
        launch.options.insert(LAUNCH_OPTION.into(), monitor.into());
    }
    launch
}

/// The output a display is made on for `launch`, and what it remembers of the choice.
/// `keeps`: the stream takes the display as it is, such as one it joins.
fn selected(f: &Fixture, launch: &Launch, config: &Config, keeps: bool) -> (String, Named) {
    let selection = select_virtual_mode(
        &f.host,
        launch,
        None,
        config,
        client_display(launch),
        false,
        None,
        "usual",
        // As behind the lock screen: no virtual display is tried on the machine that runs the test.
        true,
        keeps,
    )
    .unwrap();
    assert!(!selection.virtual_mode);
    (selection.output, selection.launch_monitor)
}

fn warned(launch: &Launch) -> bool {
    launch
        .warnings
        .snapshot()
        .iter()
        .any(|warning| warning.code == LAUNCH_MONITOR_UNAVAILABLE)
}

fn named(monitor: &str, missed: bool) -> Named {
    Named {
        named: Some(monitor.into()),
        missed,
    }
}

#[test]
fn the_display_is_made_on_the_monitor_the_launch_names() {
    let (f, config) = host_with(&["mon-a", "mon-b"]);
    let launch = naming(&f, Some("mon-b"));
    assert_eq!(
        selected(&f, &launch, &config, false),
        ("mon-b".to_owned(), named("mon-b", false))
    );
    assert!(!warned(&launch));
    // Without a choice, and for a stream that takes a display as it is, nothing changes.
    let usual = ("usual".to_owned(), Named::default());
    assert_eq!(selected(&f, &naming(&f, None), &config, false), usual);
    assert_eq!(selected(&f, &launch, &config, true), usual);
}

#[test]
fn the_usual_display_is_made_while_the_monitor_is_away_and_the_launch_is_warned() {
    let (f, config) = host_with(&["mon-a"]);
    let launch = naming(&f, Some("mon-b"));
    assert_eq!(
        selected(&f, &launch, &config, false),
        ("usual".to_owned(), named("mon-b", true))
    );
    assert!(warned(&launch));
    // Tried once more with the monitor back, the same launch has nothing left to warn of.
    on(&f, &["mon-a", "mon-b"]);
    assert_eq!(selected(&f, &launch, &config, false).0, "mon-b");
    assert!(!warned(&launch));
}

/// Someone who joins a stream sees what its owner sees.
#[test]
fn a_guest_does_not_choose_the_monitor() {
    let (f, config) = host_with(&["mon-a", "mon-b"]);
    for guest in [
        butterpollo_session::multiclient::LAUNCH_OPTION,
        butterpollo_session::session::GUEST_ROOM_OPTION,
    ] {
        let mut launch = naming(&f, Some("mon-b"));
        // Guest rooms are opened by browsers.
        launch.transport = butterpollo_session::session::Transport::WebRtc;
        launch.options.insert(guest.into(), "1".into());
        assert_eq!(
            selected(&f, &launch, &config, false),
            ("usual".into(), Named::default()),
            "{guest}"
        );
        assert!(!warned(&launch), "{guest}");
    }
}

/// Whether `launch` takes the display kept from one that named `kept`.
fn takes(f: &Fixture, config: &Config, kept: &Named, launch: &Launch) -> bool {
    let display = retained_monitor(&f.host, config, false, kept.clone());
    f.host
        .app_display
        .lock()
        .unwrap()
        .insert(launch.client.uuid.clone(), (display, None));
    let taken = take_retained_display(&f.host, launch, config, None, |_| true, |_| true).is_ok();
    f.host.app_display.lock().unwrap().clear();
    taken
}

#[test]
fn a_kept_display_serves_only_a_launch_that_names_the_same_monitor() {
    let (f, config) = host_with(&["mon-a", "mon-b"]);
    let usual = Named::default();
    for (kept, wanted, taken) in [
        (&usual, None, true),
        (&usual, Some("mon-b"), false),
        (&named("mon-b", false), Some("mon-b"), true),
        (&named("mon-b", false), Some("MON-B"), true),
        (&named("mon-b", false), Some("mon-a"), false),
        (&named("mon-b", false), None, false),
    ] {
        assert_eq!(
            takes(&f, &config, kept, &naming(&f, wanted)),
            taken,
            "{kept:?} for {wanted:?}"
        );
    }
}

#[test]
fn a_display_made_while_its_monitor_was_away_is_kept_until_the_monitor_is_back() {
    let (f, config) = host_with(&["mon-a"]);
    let missed = named("mon-b", true);
    let launch = naming(&f, Some("mon-b"));
    assert!(takes(&f, &config, &missed, &launch));
    // The stream that takes it is told again why it shows the usual monitor.
    assert!(warned(&launch));
    on(&f, &["mon-a", "mon-b"]);
    let launch = naming(&f, Some("mon-b"));
    assert!(!takes(&f, &config, &missed, &launch));
    assert!(!warned(&launch));
}

#[test]
fn a_device_that_may_not_choose_keeps_the_usual_display() {
    let (f, config) = host_with(&["mon-a", "mon-b"]);
    let mut launch = naming(&f, Some("mon-b"));
    launch.client.perm &= !butterpollo_input_policy::input::KEYBOARD_PERMISSION;
    assert!(takes(&f, &config, &Named::default(), &launch));
    assert!(!takes(&f, &config, &named("mon-b", false), &launch));
}

#[test]
fn a_kept_virtual_display_serves_its_stream_whatever_monitor_the_launch_names() {
    let (f, mut config) = host_with(&["mon-a", "mon-b"]);
    config
        .values
        .insert("virtual_display_mode".into(), "per_client".into());
    let launch = naming(&f, Some("mon-b"));
    let uuid = &launch.client.uuid;
    f.host.app_display.lock().unwrap().insert(
        uuid.clone(),
        (retained_on(&f.host, &config, uuid, false), None),
    );
    assert!(take_retained_display(&f.host, &launch, &config, None, |_| true, |_| true).is_ok());
    f.host.app_display.lock().unwrap().clear();
}
