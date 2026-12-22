//! The parts of an XInput pad that need no driver: what is sent, and which pads there may be.

use super::*;
use crate::input::gamepad_backend;

#[test]
fn moonlight_buttons_sticks_and_triggers_arrive_as_xinput_has_them() {
    let sticks = [-32768, 32767, 1, -2];
    // A, B, X, Y, the bumpers, D-pad, Start, Back, both stick clicks and Guide.
    let pad = state(0xF7FF, 1, 255, &sticks);
    assert_eq!(pad.buttons, 0xF7FF);
    assert_eq!((pad.left_trigger, pad.right_trigger), (1, 255));
    assert_eq!(
        [pad.left_x, pad.left_y, pad.right_x, pad.right_y],
        sticks,
        "left first, X before Y"
    );
    assert_eq!(state(0x1000, 0, 0, &[0; 4]).buttons, 0x1000, "A");
    assert_eq!(state(0x0400, 0, 0, &[0; 4]).buttons, GUIDE);
    assert_eq!(state(0x20_0000, 0, 0, &[0; 4]).buttons, GUIDE, "Share");
    // Paddles, the touchpad's click and the bit no Xbox pad has.
    assert_eq!(state(0x1F_0800, 0, 0, &[0; 4]).buttons, 0);
}

#[test]
fn every_state_sent_is_one_the_driver_takes() {
    for charge in 0..=6 {
        for percent in 0..=255 {
            let battery = battery(charge, percent);
            assert!(battery.is_valid(), "{charge} {percent}: {battery:?}");
            let sent = Submit {
                state: state(u32::MAX, 9, 8, &[7, 6, 5, 4]),
                battery,
            };
            assert_eq!(Submit::from_bytes(&sent.to_bytes()), Some(sent));
        }
    }
    for player in 0..MAX_PADS {
        for session in [None, Some(1), Some(7)] {
            let sent = PadIdentity { player, session };
            assert_eq!(PadIdentity::from_bytes(&sent.to_bytes()), Some(sent));
        }
    }
}

#[test]
fn only_a_controller_on_its_battery_shows_a_level() {
    let shown = |percent| {
        let battery = battery(2, percent);
        (battery.kind, battery.level)
    };
    assert_eq!(shown(0), (Battery::NIMH, 0));
    assert_eq!(shown(9), (Battery::NIMH, 0));
    assert_eq!(shown(10), (Battery::NIMH, 1));
    assert_eq!(shown(40), (Battery::NIMH, 2));
    assert_eq!(shown(70), (Battery::NIMH, 3));
    assert_eq!(shown(100), (Battery::NIMH, 3));
    // A client that doesn't know the charge must not look empty.
    assert_eq!(shown(255), (Battery::UNKNOWN, Battery::FULL));
    // Unknown, none, charging, on the cable, full.
    for charge in [0, 1, 3, 4, 5] {
        assert_eq!(battery(charge, 5), Battery::default());
    }
}

#[test]
fn rumble_is_reported_once_per_change() {
    let mut seen = 0;
    let feedback = |sequence, large_motor, small_motor| Feedback {
        sequence,
        large_motor,
        small_motor,
        led: 6,
    };
    assert_eq!(rumble(&mut seen, feedback(0, 0, 0)), None, "a new pad");
    let on = rumble(&mut seen, feedback(1, 255, 1));
    assert_eq!(on, Some((4, vec![255, 255, 1, 1, 0, 0, 0, 0])));
    assert_eq!(rumble(&mut seen, feedback(1, 255, 1)), None);
    // On and off again between two polls still says off.
    let off = rumble(&mut seen, feedback(3, 0, 0));
    assert_eq!(off, Some((4, vec![0; 8])));
}

#[test]
fn a_fifth_pad_is_refused_with_the_reason_until_one_leaves() {
    let mut players: Vec<_> = (0..MAX_PADS)
        .map(|_| Player::reserve().expect("a free number"))
        .collect();
    let numbers: Vec<_> = players.iter().map(|player| player.0).collect();
    assert_eq!(numbers, [0, 1, 2, 3]);
    let refused = Player::reserve().err().expect("no fifth number");
    assert!(refused.to_string().contains("four"), "{refused}");
    // Another client's request for one fails the same way, and isn't held against it later.
    let mut client = Client::open(None);
    assert!(client.plug(0).is_err());
    assert!(client.failed.is_none());
    drop(players.remove(1));
    assert_eq!(Player::reserve().expect("the freed number").0, 1);
}

#[test]
fn a_pad_that_would_not_start_is_not_tried_again_at_once() {
    let mut client = Client::open(None);
    client.failed = Some((Instant::now(), "Code 52".into()));
    let asked = Instant::now();
    let refused = client.plug(3).unwrap_err();
    assert_eq!(refused.to_string(), "Code 52");
    assert!(asked.elapsed() < Duration::from_secs(1));
    // The number it asked for is free again.
    assert!(client.pads.is_empty());
}

#[test]
fn requests_for_a_pad_that_is_not_there_fail() {
    let mut client = Client::open(None);
    assert!(client.submit(0, 0, 0, 0, &[0; 4]).is_err());
    assert!(client.battery(0, 2, 50).is_err());
    assert!(client.feedback(0).is_err());
    assert!(client.unplug(0).is_err());
}

/// The pads create a controller again on Windows' "device removed", and open the whole driver
/// again only when it refuses their handle, which an XInput pad's can't mean.
#[test]
fn a_vanished_device_brings_the_pad_back_and_not_the_whole_driver() {
    for code in [
        ERROR_INVALID_HANDLE,
        ERROR_DEVICE_NOT_CONNECTED,
        ERROR_DRIVER_PROCESS_TERMINATED,
    ] {
        let error = gone(code.into());
        assert!(!gamepad_backend::driver_lost(&error), "{error:#}");
        let windows = error.downcast_ref::<windows::core::Error>();
        assert_eq!(windows.unwrap().code(), ERROR_DEVICE_REMOVED.to_hresult());
    }
}

#[test]
fn devices_of_different_pads_never_share_a_name() {
    let names: std::collections::BTreeSet<_> = (0..MAX_PADS)
        .flat_map(|player| (0..NAMES).map(move |name| device_name(player, name)))
        .collect();
    assert_eq!(names.len(), usize::from(MAX_PADS * NAMES));
    // A backslash would end the instance ID early.
    assert!(
        names
            .iter()
            .all(|name| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
    );
}

#[test]
fn waiting_ends_with_the_answer_or_with_the_time() {
    let mut asked = 0;
    let until = Instant::now() + Duration::from_secs(5);
    let found = wait_until(until, || {
        asked += 1;
        (asked == 3).then_some("here")
    });
    assert_eq!((found, asked), (Some("here"), 3));
    // A time that has passed still asks once.
    assert_eq!(wait_until(Instant::now(), || Some(1)), Some(1));
    assert_eq!(wait_until(Instant::now(), || None::<u8>), None);
}
