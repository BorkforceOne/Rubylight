//! Unit tests for monitor-switch guardrails and CaptureKey isolation.

use super::super::*;

#[test]
fn monitor_switch_allowed_enforces_role_mode_and_keyboard_permission() {
    use butterpollo_input_policy::input::KEYBOARD_PERMISSION;
    let f = crate::state::test_support::Fixture::new();
    let config = Config::default();

    let allowed = f.client(u32::MAX);
    let owner_stream = f.session(allowed.clone(), Role::Stream);
    assert!(monitor_switch_allowed(&owner_stream, &config));

    // Disallowed roles.
    let remote = f.session(allowed.clone(), Role::RemoteMonitor);
    assert!(!monitor_switch_allowed(&remote, &config));
    let input_only = f.session(allowed.clone(), Role::InputOnly);
    assert!(!monitor_switch_allowed(&input_only, &config));

    // Disallowed without keyboard permission.
    let no_kb = f.client(u32::MAX ^ KEYBOARD_PERMISSION);
    let no_kb_session = f.session(no_kb, Role::Stream);
    assert!(!monitor_switch_allowed(&no_kb_session, &config));

    // Disallowed for joined guest sessions.
    let mut guest_launch = f.launch(allowed.clone(), Role::Stream);
    guest_launch.options.insert(
        butterpollo_session::multiclient::LAUNCH_OPTION.into(),
        "7".into(),
    );
    let guest = Session::new(guest_launch, Default::default());
    assert!(!monitor_switch_allowed(&guest, &config));

    // Disallowed for Nucleus Co-op sessions.
    let mut coop_launch = f.launch(allowed, Role::Stream);
    coop_launch.nucleus = Some(butterpollo_session::session::Seat {
        session: 1,
        slot: 0,
    });
    let coop = Session::new(coop_launch, Default::default());
    assert!(!monitor_switch_allowed(&coop, &config));

    // Disallowed in background mode.
    let mut background = Config::default();
    butterpollo_session::background::apply(&mut background);
    assert!(!monitor_switch_allowed(&owner_stream, &background));

    // Disallowed for configured single-window capture (`output_name = window:...`).
    let mut window_cfg = Config::default();
    window_cfg.values.insert(
        "output_name".into(),
        r"window:0x1234/56@\\.\DISPLAY1".into(),
    );
    assert!(!monitor_switch_allowed(&owner_stream, &window_cfg));
}

#[test]
fn capture_key_switch_scope_isolates_independent_owners_and_disallowed_roles() {
    let config = Config::default();
    let base = CaptureKey::new("wgc", r"\\.\DISPLAY1", false, &config, "");
    let owner_a = CaptureKey::new("wgc", r"\\.\DISPLAY1", false, &config, "")
        .with_switch_scope(Some("owner-a".into()));
    let owner_a_dup = CaptureKey::new("wgc", r"\\.\DISPLAY1", false, &config, "")
        .with_switch_scope(Some("owner-a".into()));
    let owner_b = CaptureKey::new("wgc", r"\\.\DISPLAY1", false, &config, "")
        .with_switch_scope(Some("owner-b".into()));
    assert_eq!(owner_a, owner_a_dup);
    assert_ne!(owner_a, owner_b);
    assert_ne!(owner_a, base);
}

#[test]
fn switch_scope_shares_capture_across_streams_on_same_virtual_display_and_isolates_separate_ones() {
    let f = crate::state::test_support::Fixture::new();
    let config = Config::default();

    let mut client_a = f.client(u32::MAX);
    client_a.uuid = "device-a".into();
    let session_a = f.session(client_a, Role::Stream);

    let mut client_b = f.client(u32::MAX);
    client_b.uuid = "device-b".into();
    let session_b = f.session(client_b, Role::Stream);

    // Non-guest stream joining device-a's virtual display (e.g. Stream here too on a game)
    // shares device-a's switch_scope so both share one idd-push capture worker.
    let owner_vd =
        crate::display_session::test_support::retained_on(&f.host, &config, "device-a", false);
    let joined_vd =
        crate::display_session::test_support::retained_on(&f.host, &config, "device-a", true);
    assert_eq!(
        Media::switch_scope(&f.host, &session_a, &config, &owner_vd).as_deref(),
        Some("device-a")
    );
    assert_eq!(
        Media::switch_scope(&f.host, &session_b, &config, &joined_vd).as_deref(),
        Some("device-a")
    );

    // Shared virtual display mode: both devices share the shared GUID's capture scope.
    let shared_a =
        crate::display_session::test_support::retained_on(&f.host, &config, "shared-guid", false);
    let shared_b =
        crate::display_session::test_support::retained_on(&f.host, &config, "shared-guid", false);
    assert_eq!(
        Media::switch_scope(&f.host, &session_a, &config, &shared_a),
        Media::switch_scope(&f.host, &session_b, &config, &shared_b)
    );

    // Separate per-client virtual displays (e.g. two Desktop streams) stay isolated.
    let own_b =
        crate::display_session::test_support::retained_on(&f.host, &config, "device-b", false);
    assert_ne!(
        Media::switch_scope(&f.host, &session_a, &config, &owner_vd),
        Media::switch_scope(&f.host, &session_b, &config, &own_b)
    );

    // Independent physical display streams remain isolated by client UUID.
    let phys_a =
        crate::display_session::test_support::retained_output(&f.host, &config, r"\\.\DISPLAY1");
    let phys_b =
        crate::display_session::test_support::retained_output(&f.host, &config, r"\\.\DISPLAY1");
    assert_eq!(
        Media::switch_scope(&f.host, &session_a, &config, &phys_a).as_deref(),
        Some("device-a")
    );
    assert_eq!(
        Media::switch_scope(&f.host, &session_b, &config, &phys_b).as_deref(),
        Some("device-b")
    );
}
