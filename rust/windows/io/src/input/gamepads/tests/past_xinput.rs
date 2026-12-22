//! Xbox pads past Windows' four XInput players: who becomes a DualShock 4, who stays, and what
//! the stream says.

use super::*;
use butterpollo_input_policy::input_policy::{
    VHF_DS4, VHF_DUALSENSE, VHF_XBOX_SERIES, XINPUT_X360,
};

/// Pads of a driver with every profile, sharing `xinput` with the other streams of a test.
fn stream(configured: u16, xinput: &'static XinputPlayers) -> Gamepads {
    let mut pads = scripted_pads();
    pads.profile = configured;
    pads.available = !0;
    pads.xinput = xinput;
    pads.set_warnings(Default::default());
    pads
}

fn players() -> &'static XinputPlayers {
    Box::leak(Box::new(XinputPlayers::new()))
}

fn arrive(pads: &mut Gamepads, id: u8, kind: u8) {
    pads.apply(&Event::Arrival {
        id,
        kind,
        capabilities: 0,
        buttons: 0,
    })
    .unwrap();
}

fn profiles(pads: &Gamepads) -> Vec<u16> {
    pads.profiles.values().copied().collect()
}

fn notice(pads: &Gamepads) -> Option<String> {
    let warnings = pads.warnings.snapshot();
    let found = warnings.iter().find(|w| w.code == "input_xinput_full");
    found.map(|w| w.message.clone())
}

#[test]
fn the_fifth_xbox_pad_is_a_dualshock_4_and_the_first_four_stay() {
    let _stranded = stranded_slots();
    for configured in [0, VHF_XBOX_SERIES] {
        let mut pads = stream(configured, players());
        for id in 0..4 {
            arrive(&mut pads, id, 1);
        }
        assert_eq!(profiles(&pads), [VHF_XBOX_SERIES; 4]);
        assert_eq!(notice(&pads), None);
        for id in 4..8 {
            arrive(&mut pads, id, 1);
        }
        assert_eq!(profiles(&pads)[..4], [VHF_XBOX_SERIES; 4]);
        assert_eq!(profiles(&pads)[4..], [VHF_DS4; 4]);
        assert!(
            notice(&pads)
                .unwrap()
                .starts_with("Controllers 5, 6, 7 and 8 play")
        );
        // Older SDL games still get their fix for the four they find by XInput.
        assert_eq!(pads.vhf_xbox_pads(), 0b1111);
        // Every state asks for the pad again: none may be plugged a second time.
        let calls = script(&mut pads).calls.len();
        for id in 0..8 {
            pads.apply(&state(id, 0xff)).unwrap();
        }
        let after = &script(&mut pads).calls[calls..];
        assert!(
            after.iter().all(|call| call.starts_with("submit")),
            "{after:?}"
        );
        // Back stands for the touchpad the player's controller lacks, on these pads alone.
        assert_eq!(pads.profile_buttons(4, 0x20), 0x10_0020);
        assert_eq!(pads.profile_buttons(3, 0x20), 0x20);
    }
}

#[test]
fn a_freed_place_goes_to_the_next_arrival_and_changes_no_pad_in_play() {
    let _stranded = stranded_slots();
    let mut pads = stream(0, players());
    for id in 0..5 {
        arrive(&mut pads, id, 1);
    }
    pads.apply(&state(4, 0b1_1110)).unwrap();
    arrive(&mut pads, 4, 1);
    assert_eq!(pads.profiles[&4], VHF_DS4, "it plays on as it is");
    arrive(&mut pads, 5, 1);
    assert_eq!(pads.profiles[&5], VHF_XBOX_SERIES);
    // The DualShock 4 leaves: its notice goes, and it comes back as whatever is free then.
    pads.apply(&state(1, 0b00_1110)).unwrap();
    assert_eq!(notice(&pads), None);
    arrive(&mut pads, 4, 1);
    assert_eq!(pads.profiles[&4], VHF_XBOX_SERIES);
}

#[test]
fn the_places_are_the_whole_pcs() {
    let _stranded = stranded_slots();
    let xinput = players();
    let mut first = stream(0, xinput);
    let mut second = stream(0, xinput);
    for id in 0..3 {
        arrive(&mut first, id, 1);
    }
    arrive(&mut second, 0, 1);
    arrive(&mut second, 1, 1);
    assert_eq!(profiles(&second), [VHF_XBOX_SERIES, VHF_DS4]);
    assert_eq!(
        notice(&first),
        None,
        "only the stream it happened to is told"
    );
    assert!(notice(&second).unwrap().starts_with("Controller 2 plays"));
    drop(first);
    arrive(&mut second, 2, 1);
    assert_eq!(second.profiles[&2], VHF_XBOX_SERIES);
}

#[test]
fn a_type_chosen_by_hand_and_an_older_driver_keep_xbox() {
    let _stranded = stranded_slots();
    let xinput = players();
    let mut chosen = stream(VHF_XBOX_SERIES, xinput);
    chosen.policy.stand_in_past_xinput = false;
    for id in 0..6 {
        arrive(&mut chosen, id, 1);
    }
    assert_eq!(profiles(&chosen), [VHF_XBOX_SERIES; 6]);
    assert_eq!(notice(&chosen), None);
    // They take places all the same.
    let mut other = stream(0, xinput);
    arrive(&mut other, 0, 1);
    assert_eq!(other.profiles[&0], VHF_DS4);
    // Choosing the type while it plays gives the Xbox pad back.
    let mut policy = other.policy.clone();
    policy.stand_in_past_xinput = false;
    other.set_policy(policy).unwrap();
    assert_eq!(other.profiles[&0], VHF_XBOX_SERIES);
    assert_eq!(notice(&other), None);

    let mut old = stream(0, xinput);
    old.available = 1 << (VHF_XBOX_SERIES - 1);
    arrive(&mut old, 0, 1);
    assert_eq!(old.profiles[&0], VHF_XBOX_SERIES);
}

#[test]
fn other_controllers_take_no_place() {
    let _stranded = stranded_slots();
    let mut pads = stream(0, players());
    for id in 0..4 {
        arrive(&mut pads, id, 2);
    }
    for id in 4..8 {
        arrive(&mut pads, id, 1);
    }
    assert_eq!(profiles(&pads)[..4], [VHF_DUALSENSE; 4]);
    assert_eq!(profiles(&pads)[4..], [VHF_XBOX_SERIES; 4]);
    // One that turns out to be a PlayStation controller gives its place back.
    arrive(&mut pads, 4, 2);
    arrive(&mut pads, 8, 1);
    assert_eq!(pads.profiles[&8], VHF_XBOX_SERIES);
}

/// #138: pads opened again after the driver refused the last ones keep their types, whatever
/// order the arrivals are replayed in, and a stream that takes them over is told again.
#[test]
fn a_driver_loss_or_a_new_stream_keeps_the_types_and_the_notice() {
    let _stranded = stranded_slots();
    let xinput = players();
    let mut before = stream(0, xinput);
    for id in 0..5 {
        arrive(&mut before, id, 1);
    }
    let memory = before.memory();
    drop(before);
    let mut after = stream(0, xinput);
    after.remember(memory);
    for id in [4, 0, 1, 2, 3] {
        arrive(&mut after, id, 1);
    }
    assert_eq!(profiles(&after)[..4], [VHF_XBOX_SERIES; 4]);
    assert_eq!(after.profiles[&4], VHF_DS4);
    after.set_warnings(Default::default());
    assert!(notice(&after).is_some());
}

/// #224: the pad that works without focus is one of XInput's four as well. Nothing stands in for
/// it, so past the fourth it is refused with the reason instead of being there unseen.
#[test]
fn a_pad_that_works_without_focus_takes_a_place_and_is_never_replaced() {
    let _stranded = stranded_slots();
    let xinput = players();
    let mut unfocused = stream(XINPUT_X360, xinput);
    arrive(&mut unfocused, 0, 1);
    assert_eq!(profiles(&unfocused), [XINPUT_X360]);
    let mut xbox = stream(0, xinput);
    for id in 0..4 {
        arrive(&mut xbox, id, 1);
    }
    assert_eq!(profiles(&xbox)[..3], [VHF_XBOX_SERIES; 3]);
    assert_eq!(xbox.profiles[&3], VHF_DS4, "four with the unfocused pad");
    let fifth = Event::Arrival {
        id: 1,
        kind: 1,
        capabilities: 0,
        buttons: 0,
    };
    let refused = unfocused.apply(&fifth).unwrap_err();
    assert!(format!("{refused:#}").contains("four are connected"));
    assert_eq!(profiles(&unfocused), [XINPUT_X360]);
    drop(xbox);
    unfocused.apply(&fifth).unwrap();
    assert_eq!(profiles(&unfocused), [XINPUT_X360; 2]);
}

/// Batch 1 keeps each controller's battery for pads made later: this one has a battery too.
#[test]
fn a_pad_that_works_without_focus_shows_the_battery() {
    let _stranded = stranded_slots();
    let mut pads = stream(XINPUT_X360, players());
    pads.apply(&Event::Battery {
        id: 0,
        state: 2,
        percent: 40,
    })
    .unwrap();
    arrive(&mut pads, 0, 1);
    let slot = u32::from(pads.active[&0]);
    assert_eq!(script(&mut pads).battery_calls, [(slot, 2, 40)]);
}
