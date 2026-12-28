use super::Announcements;
use butterpollo_input_policy::input::Input;
use butterpollo_input_policy::input_policy::CTYPE_STEAM;
use butterpollo_input_policy::steam_pad::{LI_CCAP_STEAM_ATTRIBUTES, SteamAttributes};
use rubylight_protocol::controller_identity::{ControllerIdentity, NINTENDO, SWITCH2_PRO, VALVE};

fn identity(controller: u8, vendor: u16, product: u16) -> Input {
    Input::ControllerIdentity(ControllerIdentity {
        controller,
        vendor,
        product,
    })
}

fn arrival(id: u8, kind: u8, capabilities: u16) -> Input {
    Input::Arrival {
        id,
        kind,
        capabilities,
        buttons: 0x1000,
    }
}

fn attributes(controller: u8, firmware_build_time: u32) -> Input {
    Input::SteamAttributes(SteamAttributes {
        controller,
        valid_mask: 1,
        firmware_build_time,
        ..Default::default()
    })
}

fn battery(id: u8, percent: u8) -> Input {
    Input::Battery {
        id,
        state: 2,
        percent,
    }
}

fn state(active: u16) -> Input {
    Input::Controller {
        id: 0,
        active,
        buttons: 0,
        left_trigger: 0,
        right_trigger: 0,
        sticks: [0; 4],
    }
}

fn steam_controller(id: u8) -> Vec<Input> {
    vec![
        identity(
            id,
            VALVE,
            rubylight_protocol::controller_identity::STEAM_CONTROLLER_2026_PUCK,
        ),
        arrival(id, CTYPE_STEAM, LI_CCAP_STEAM_ATTRIBUTES | 0x30),
        attributes(id, 123),
        battery(id, 80),
    ]
}

#[test]
fn view_only_and_back_replays_once_and_keeps_the_memory() {
    let mut announcements = Announcements::default();
    let setup = steam_controller(0);
    for event in &setup {
        announcements.observe(event);
    }
    announcements.observe(&state(1));
    assert!(
        announcements.take_replay(1).is_empty(),
        "a normal stream replays nothing"
    );

    announcements.require_replay();
    announcements.observe(&state(1)); // dropped while view-only
    assert_eq!(announcements.take_replay(1), setup);
    assert!(
        announcements.take_replay(1).is_empty(),
        "only the first state replays"
    );

    announcements.require_replay();
    assert_eq!(
        announcements.take_replay(1),
        setup,
        "the memory survives the gap"
    );
}

#[test]
fn a_guest_started_view_only_replays_when_permission_returns() {
    let mut announcements = Announcements::default();
    let setup = steam_controller(0);
    for event in &setup {
        announcements.observe(event);
        announcements.require_replay(); // each packet was dropped
    }
    announcements.observe(&state(1));
    announcements.require_replay();
    assert_eq!(announcements.take_replay(1), setup);
}

#[test]
fn a_controller_swapped_while_view_only_replays_the_new_announcements() {
    let mut announcements = Announcements::default();
    let old = steam_controller(0);
    for event in &old {
        announcements.observe(event);
    }
    announcements.observe(&state(1));
    announcements.require_replay();
    let new = vec![
        identity(0, NINTENDO, SWITCH2_PRO),
        arrival(0, 1, 0x30),
        battery(0, 40),
    ];
    for event in &new {
        announcements.observe(event);
    }
    announcements.observe(&state(1));
    announcements.require_replay();
    assert_eq!(announcements.take_replay(1), new);
}

#[test]
fn a_controller_that_left_while_view_only_is_not_restored() {
    let mut announcements = Announcements::default();
    let setup = steam_controller(0);
    for event in &setup {
        announcements.observe(event);
    }
    announcements.observe(&state(1));
    announcements.require_replay();
    announcements.observe(&state(0)); // its slot leaves the active mask while dropped
    announcements.observe(&state(1)); // a different controller takes it without announcements
    assert!(announcements.take_replay(1).is_empty());
}

#[test]
fn an_identity_before_its_arrival_survives_an_empty_active_mask() {
    let mut announcements = Announcements::default();
    let pending = identity(1, NINTENDO, SWITCH2_PRO);
    announcements.observe(&pending);
    announcements.observe(&state(0));
    announcements.require_replay();
    assert_eq!(announcements.take_replay(0b10), vec![pending]);
}

#[test]
fn an_unplug_without_dropped_input_replays_on_the_first_state() {
    let mut announcements = Announcements::new(4);
    let setup = steam_controller(0);
    for event in &setup {
        announcements.observe(event);
    }
    announcements.observe(&state(1));
    announcements.observe_epoch(4);
    assert!(announcements.take_replay(1).is_empty());
    announcements.observe_epoch(5); // Pool::unplug took the pads away while no packet came
    assert_eq!(announcements.take_replay(1), setup);
    announcements.observe_epoch(5);
    assert!(announcements.take_replay(1).is_empty());
}

#[test]
fn a_new_stream_does_not_inherit_the_old_announcements() {
    let mut old = Announcements::default();
    for event in &steam_controller(0) {
        old.observe(event);
    }
    old.observe(&state(1));
    old.require_replay();

    let mut next = Announcements::default();
    let new_setup = vec![
        identity(0, NINTENDO, SWITCH2_PRO),
        arrival(0, 1, 0x30),
        battery(0, 40),
    ];
    for event in &new_setup {
        next.observe(event);
    }
    next.observe(&state(1));
    assert!(
        next.take_replay(1).is_empty(),
        "a new stream replays nothing"
    );
}
