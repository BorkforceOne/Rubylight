// Copyright (c) 2026 RamazanKara (https://github.com/RamazanKara/Rubylight)
// SPDX-License-Identifier: MIT

//! Every request a program can send a pad, right and wrong, and who may send it.

extern crate std;

use super::host::{self, Feedback, PadIdentity, Submit};
use super::pad::{
    Answer, MAX_CLIENTS, MAX_CLIENTS_PER_PROCESS, MAX_REPLY, MAX_WAITS_PER_CLIENT, Opener, Request,
    Side, XinputPad,
};
use super::wire::{self, Battery, PadState};
use super::{HARDWARE_ID, MAX_PADS, Refusal, container_id};
use crate::protocol::{CONTROLLER_CONTAINER_BASE, Profile};
use std::vec::Vec;

const HOST: usize = 1;
const HOST_PROCESS: u32 = 100;
const GAME: usize = 2;
const GAME_PROCESS: u32 = 200;

/// The three-byte request most codes take: version 1.1, pad 0.
const PAD_0: [u8; 3] = [1, 1, 0];
/// A wait for the next change, and the question whether this program has the input.
const WAIT: [u8; 4] = [2, 1, 0, 3];
const FOCUS: [u8; 4] = [2, 1, 0, 2];

const STATE: PadState = PadState {
    buttons: 0x1001 | wire::GUIDE,
    left_trigger: 0x7F,
    right_trigger: 0xFF,
    left_x: -32768,
    left_y: 32767,
    right_x: 0x0102,
    right_y: -2,
};

struct Bench {
    pad: XinputPad,
    reply: [u8; MAX_REPLY],
}

impl Bench {
    /// A plugged pad with a game reading it.
    fn plugged(session: Option<u32>) -> Self {
        let mut bench = Self {
            pad: XinputPad::new(),
            reply: [0xEE; MAX_REPLY],
        };
        bench.pad.open(host_opener()).unwrap();
        assert_eq!(
            bench.plug(PadIdentity { player: 0, session }),
            Answer::Plugged
        );
        bench.pad.open(game(GAME, GAME_PROCESS, session)).unwrap();
        bench
    }
    fn send(
        &mut self,
        handle: usize,
        process: u32,
        code: u32,
        input: &[u8],
        room: usize,
    ) -> Answer {
        self.pad.request(
            Request {
                handle,
                process,
                code,
                input,
                output_len: room,
            },
            &mut self.reply,
        )
    }
    fn plug(&mut self, identity: PadIdentity) -> Answer {
        self.send(
            HOST,
            HOST_PROCESS,
            host::IOCTL_PLUG,
            &identity.to_bytes(),
            0,
        )
    }
    fn submit(&mut self, state: PadState) -> Answer {
        let submit = Submit {
            state,
            battery: Battery::default(),
        };
        self.send(
            HOST,
            HOST_PROCESS,
            host::IOCTL_SUBMIT,
            &submit.to_bytes(),
            0,
        )
    }
    fn game(&mut self, code: u32, input: &[u8], room: usize) -> Answer {
        self.send(GAME, GAME_PROCESS, code, input, room)
    }
    /// The reply of a request that must succeed.
    fn read(&mut self, code: u32, input: &[u8], room: usize) -> Vec<u8> {
        match self.game(code, input, room) {
            Answer::Done(len) => self.reply[..len].to_vec(),
            other => panic!("{code:#x}: {other:?}"),
        }
    }
    fn feedback(&mut self) -> Feedback {
        let answer = self.send(HOST, HOST_PROCESS, host::IOCTL_FEEDBACK, &[], Feedback::LEN);
        assert_eq!(answer, Answer::Done(Feedback::LEN));
        Feedback::from_bytes(&self.reply[..Feedback::LEN]).unwrap()
    }
}

fn host_opener() -> Opener {
    Opener {
        handle: HOST,
        process: HOST_PROCESS,
        side: Side::Host,
        privileged: true,
        session: Some(1),
    }
}

fn game(handle: usize, process: u32, session: Option<u32>) -> Opener {
    Opener {
        handle,
        process,
        side: Side::Reader,
        privileged: false,
        session,
    }
}

const REFUSED: fn(Refusal) -> Answer = Answer::Refused;

#[test]
fn codes_and_names_are_the_documented_ones() {
    for (code, documented) in [
        (wire::GET_INFORMATION, 0x8000_6000u32),
        (wire::GET_CAPABILITIES, 0x8000_E004),
        (wire::GET_LED_STATE, 0x8000_E008),
        (wire::GET_STATE, 0x8000_E00C),
        (wire::SET_STATE, 0x8000_A010),
        (wire::WAIT_GUIDE_BUTTON, 0x8000_E014),
        (wire::GET_BATTERY, 0x8000_E018),
        (wire::POWER_DOWN, 0x8000_A01C),
        (wire::GET_AUDIO_DEVICE, 0x8000_E020),
        (wire::GET_MANAGEMENT_DRIVER, 0x8000_6380),
        (wire::WAIT_SYSTEM_BUTTONS, 0x8000_E384),
        (wire::WAIT_FOR_INPUT, 0x8000_E3AC),
        (wire::GET_INFORMATION_EX, 0x8000_E3FC),
        (host::IOCTL_PLUG, 0x0022_E100),
        (host::IOCTL_SUBMIT, 0x0022_E104),
        (host::IOCTL_FEEDBACK, 0x0022_E108),
        (host::IOCTL_PAD_INFO, 0x0022_610C),
    ] {
        assert_eq!(code, documented, "{code:#x}");
    }
    let (first, ..) = crate::guid_fields(wire::INTERFACE_GUID);
    assert_eq!(first, 0xEC87_F1E3);
    // The INF is the other half of this name.
    let inf = include_str!("../../../rubylight-vgamepad/rubylight_vgamepad.inx");
    let models = inf.lines().filter(|line| {
        !line.starts_with(';')
            && line
                .rsplit(',')
                .next()
                .is_some_and(|id| id.trim() == HARDWARE_ID)
    });
    assert_eq!(models.count(), 2, "one line per Windows version");
}

#[test]
fn every_pad_has_a_container_of_its_own() {
    let ids: Vec<u128> = (0..MAX_PADS).map(container_id).collect();
    for (player, id) in ids.iter().enumerate() {
        assert_eq!(ids.iter().filter(|other| *other == id).count(), 1);
        assert_ne!(*id, 0);
        assert_ne!(*id, 0x0000_0000_0000_0000_FFFF_FFFF_FFFF_FFFF, "embedded");
        // The VHF pads and input devices use the last two bytes.
        assert_ne!(*id >> 16, CONTROLLER_CONTAINER_BASE >> 16, "pad {player}");
    }
}

#[test]
fn the_driver_offers_the_pad_as_the_reserved_xbox_360_profile() {
    assert_ne!(
        crate::profiles::available_profiles() & Profile::Xbox360.bit(),
        0
    );
    // It is no slot of the VHF device, which keeps refusing it.
    assert!(crate::profiles::find_profile(Profile::Xbox360).is_none());
}

#[test]
fn a_pad_introduces_itself_as_a_wired_xbox_360_pad() {
    let mut bench = Bench::plugged(None);
    let information = bench.read(wire::GET_INFORMATION, &[], 12);
    assert_eq!(information, [3, 1, 1, 0, 0, 0, 0, 0, 0x5E, 4, 0x8E, 2]);

    let more = bench.read(wire::GET_INFORMATION_EX, &[0; 36], 949);
    assert_eq!(more.len(), 64);
    assert_eq!(more[..12], [3, 1, 1, 1, 0, 0, 0, 0, 0x5E, 4, 0x8E, 2]);
    assert_eq!(bench.read(wire::GET_INFORMATION_EX, &[0; 36], 12).len(), 12);

    let old = bench.read(wire::GET_CAPABILITIES, &PAD_0, 24);
    assert_eq!(old[..6], [3, 1, 1, 1, 0xFF, 0xF7]);
    assert_eq!(old.len(), 24);
    let new = bench.read(wire::GET_CAPABILITIES, &[2, 1, 0], 36);
    assert_eq!(
        new[..16],
        [3, 1, 1, 1, 0x0C, 0, 0x5E, 4, 0x8E, 2, 0x10, 1, 0, 0, 0, 0]
    );
    assert_eq!(new[16..], old[4..], "both describe the same gamepad");

    assert_eq!(bench.read(wire::GET_LED_STATE, &PAD_0, 3), [0, 0, 6]);
    assert!(bench.read(wire::GET_MANAGEMENT_DRIVER, &[], 0).is_empty());
}

#[test]
fn every_fixed_reply_needs_its_room() {
    let mut bench = Bench::plugged(None);
    for (code, input, len) in [
        (wire::GET_INFORMATION, &[][..], 12),
        (wire::GET_CAPABILITIES, &PAD_0, 24),
        (wire::GET_LED_STATE, &PAD_0, 3),
        (wire::GET_STATE, &PAD_0, 29),
        (wire::GET_STATE, &[0], 20),
        (wire::GET_BATTERY, &[2, 1, 0, 0], 4),
        (host::IOCTL_PAD_INFO, &[], PadIdentity::LEN),
    ] {
        for room in 0..len {
            assert_eq!(
                bench.game(code, input, room),
                REFUSED(Refusal::BufferTooSmall),
                "{code:#x} with room for {room}"
            );
        }
        assert_eq!(bench.game(code, input, len), Answer::Done(len), "{code:#x}");
    }
}

#[test]
fn only_pad_0_exists() {
    let mut bench = Bench::plugged(None);
    for pad in [1, 3, 0xFF] {
        for code in [wire::GET_CAPABILITIES, wire::GET_LED_STATE, wire::GET_STATE] {
            assert_eq!(
                bench.game(code, &[1, 1, pad], 64),
                REFUSED(Refusal::InvalidParameter)
            );
        }
        assert_eq!(
            bench.game(wire::GET_STATE, &[pad], 64),
            REFUSED(Refusal::InvalidParameter)
        );
        assert_eq!(
            bench.game(wire::GET_BATTERY, &[2, 1, pad, 0], 64),
            REFUSED(Refusal::InvalidParameter)
        );
        assert_eq!(
            bench.game(wire::SET_STATE, &[pad, 0, 9, 9, 2], 0),
            REFUSED(Refusal::InvalidParameter)
        );
        assert_eq!(
            bench.game(wire::WAIT_FOR_INPUT, &[2, 1, pad, 3], 29),
            REFUSED(Refusal::InvalidParameter)
        );
    }
    assert_eq!(bench.feedback().sequence, 0, "no motor moved");
}

#[test]
fn a_state_reaches_the_game_byte_for_byte() {
    let mut bench = Bench::plugged(None);
    let rest = bench.read(wire::GET_STATE, &PAD_0, 29);
    assert_eq!(rest[..5], [3, 1, 1, 0, 0xFF]);
    assert_eq!(rest[11..], [0; 18], "at rest");

    assert_eq!(bench.submit(STATE), Answer::Done(0));
    let state = bench.read(wire::GET_STATE, &PAD_0, 64);
    assert_eq!(
        state,
        [
            3, 1, 1, 0, 0xFF, 2, 0, 0, 0, 0, 0x14, 0x01, 0x14, 0x7F, 0xFF, 0x00, 0x80, 0xFF, 0x7F,
            0x02, 0x01, 0xFE, 0xFF, 0, 0, 0, 0, 0, 0
        ]
    );
    // Version 1.0 has the same gamepad behind a shorter head.
    let old = bench.read(wire::GET_STATE, &[0], 64);
    assert_eq!(old[..8], [1, 0, 0xFF, 2, 0, 0, 0, 0]);
    assert_eq!(old[8..], state[11..23]);
}

#[test]
fn the_packet_number_moves_only_with_the_state() {
    let mut bench = Bench::plugged(None);
    let packet = |bench: &mut Bench| bench.read(wire::GET_STATE, &PAD_0, 29)[5];
    assert_eq!(packet(&mut bench), 1);
    bench.submit(PadState::default());
    assert_eq!(packet(&mut bench), 1, "nothing changed");
    bench.submit(STATE);
    bench.submit(STATE);
    assert_eq!(packet(&mut bench), 2);
    bench.submit(PadState::default());
    assert_eq!(packet(&mut bench), 3);
}

#[test]
fn battery_comes_from_the_client_and_a_headset_is_absent() {
    let mut bench = Bench::plugged(None);
    let read = |bench: &mut Bench, input: &[u8]| bench.read(wire::GET_BATTERY, input, 4);
    assert_eq!(read(&mut bench, &[2, 1, 0, 0]), [0, 0, 1, 3], "a cable");
    let low = Submit {
        state: PadState::default(),
        battery: Battery {
            kind: Battery::NIMH,
            level: 1,
        },
    };
    bench.send(HOST, HOST_PROCESS, host::IOCTL_SUBMIT, &low.to_bytes(), 0);
    assert_eq!(read(&mut bench, &[2, 1, 0, 0]), [0, 0, 3, 1]);
    assert_eq!(read(&mut bench, &PAD_0), [0, 0, 3, 1], "no kind named");
    assert_eq!(read(&mut bench, &[2, 1, 0, 1]), [0, 0, 0, 0]);
    assert_eq!(
        bench.game(wire::GET_BATTERY, &[2, 1, 0, 2], 4),
        REFUSED(Refusal::InvalidParameter)
    );
}

#[test]
fn rumble_and_player_light_reach_the_host() {
    let mut bench = Bench::plugged(None);
    let set = |bench: &mut Bench, input: &[u8]| bench.game(wire::SET_STATE, input, 0);
    assert_eq!(
        set(&mut bench, &[0, 7, 200, 100, wire::SET_MOTORS]),
        Answer::Done(0)
    );
    let first = bench.feedback();
    assert_eq!(
        (first.large_motor, first.small_motor, first.led),
        (200, 100, 6)
    );
    // The same again is no news; a light alone leaves the motors.
    set(&mut bench, &[0, 7, 200, 100, wire::SET_MOTORS]);
    set(&mut bench, &[0, 8, 0, 0, wire::SET_LED]);
    let second = bench.feedback();
    assert_eq!(second.sequence, first.sequence);
    assert_eq!((second.large_motor, second.led), (200, 8));
    assert_eq!(bench.read(wire::GET_LED_STATE, &PAD_0, 3)[2], 8);
    set(&mut bench, &[0, 0, 0, 0, wire::SET_MOTORS, 0xAA]);
    assert_eq!(bench.feedback().large_motor, 0);

    for short in 0..5 {
        assert_eq!(
            set(&mut bench, &[0, 7, 1, 1, 2][..short]),
            REFUSED(Refusal::InvalidParameter)
        );
    }
    assert_eq!(
        set(&mut bench, &[0, 15, 1, 1, wire::SET_LED | wire::SET_MOTORS]),
        REFUSED(Refusal::InvalidParameter)
    );
    assert_eq!(bench.feedback().large_motor, 0, "refused as a whole");
}

#[test]
fn motors_stop_with_the_program_that_ran_them() {
    let mut bench = Bench::plugged(None);
    bench.pad.open(game(3, 300, None)).unwrap();
    bench.game(wire::SET_STATE, &[0, 0, 9, 9, wire::SET_MOTORS], 0);
    assert!(!bench.pad.close(3), "a bystander");
    assert_eq!(bench.feedback().large_motor, 9);
    let before = bench.feedback().sequence;
    assert!(!bench.pad.close(GAME));
    let after = bench.feedback();
    assert_eq!((after.large_motor, after.small_motor), (0, 0));
    assert_ne!(after.sequence, before);
}

#[test]
fn a_wait_gets_each_change_once_and_misses_none() {
    let mut bench = Bench::plugged(None);
    bench.pad.open(game(3, 300, None)).unwrap();
    let wait = |bench: &mut Bench, handle, process| {
        bench.send(handle, process, wire::WAIT_FOR_INPUT, &WAIT, 29)
    };
    // Nobody has seen the pad yet, so the first wait returns at once.
    assert_eq!(wait(&mut bench, GAME, GAME_PROCESS), Answer::Done(29));
    assert_eq!(wait(&mut bench, 3, 300), Answer::Done(29));
    assert_eq!(wait(&mut bench, GAME, GAME_PROCESS), Answer::Park);

    assert_eq!(bench.submit(STATE), Answer::Changed);
    assert_eq!(
        bench.pad.wait_reply(GAME, &mut bench.reply),
        Answer::Done(29)
    );
    assert_eq!(bench.reply[..29], wire::state(2, STATE));
    // The other reader was between two waits. It still gets that change, then parks.
    assert_eq!(wait(&mut bench, 3, 300), Answer::Done(29));
    assert_eq!(wait(&mut bench, 3, 300), Answer::Park);
    assert_eq!(wait(&mut bench, GAME, GAME_PROCESS), Answer::Park);
    // Nothing new: the parked waits stay.
    assert_eq!(bench.submit(STATE), Answer::Done(0));
}

#[test]
fn a_wait_that_asks_for_focus_always_has_it() {
    let mut bench = Bench::plugged(None);
    for _ in 0..3 {
        let answer = bench.read(wire::WAIT_FOR_INPUT, &FOCUS, 29);
        assert_eq!(answer[..3], [3, 1, 3]);
        assert_eq!(answer[3..], [0; 26]);
    }
    // It carries no state, so the first real wait still does.
    assert_eq!(
        bench.game(wire::WAIT_FOR_INPUT, &WAIT, 29),
        Answer::Done(29)
    );
}

#[test]
fn a_wrong_wait_is_refused_and_too_many_are_too() {
    let mut bench = Bench::plugged(None);
    for (input, room) in [
        (&[][..], 29),
        (&WAIT[..3], 29),
        (&[1, 1, 0, 3], 29),
        (&WAIT, 28),
        (&FOCUS, 28),
    ] {
        assert_eq!(
            bench.game(wire::WAIT_FOR_INPUT, input, room),
            REFUSED(Refusal::InvalidParameter)
        );
    }
    bench.read(wire::GET_STATE, &PAD_0, 29);
    for _ in 0..MAX_WAITS_PER_CLIENT {
        assert_eq!(bench.game(wire::WAIT_FOR_INPUT, &WAIT, 29), Answer::Park);
    }
    assert_eq!(
        bench.game(wire::WAIT_FOR_INPUT, &WAIT, 29),
        REFUSED(Refusal::InsufficientResources)
    );
    // A cancelled one makes room, and cancelling what never was does no harm.
    bench.pad.wait_ended(GAME);
    assert_eq!(bench.game(wire::WAIT_FOR_INPUT, &WAIT, 29), Answer::Park);
    for _ in 0..10 {
        bench.pad.wait_ended(GAME);
        bench.pad.wait_ended(77);
    }
    assert_eq!(
        bench.submit(STATE),
        Answer::Done(0),
        "nobody waits any more"
    );
}

#[test]
fn what_a_wired_pad_lacks_is_refused() {
    let mut bench = Bench::plugged(None);
    for code in [
        wire::WAIT_GUIDE_BUTTON,
        wire::WAIT_SYSTEM_BUTTONS,
        wire::POWER_DOWN,
        wire::GET_AUDIO_DEVICE,
        0,
        0x8000_E024,
        u32::MAX,
        // The host's own requests are not for readers.
        host::IOCTL_PLUG,
        host::IOCTL_SUBMIT,
        host::IOCTL_FEEDBACK,
    ] {
        assert_eq!(
            bench.game(code, &[0; 64], 64),
            REFUSED(Refusal::InvalidDeviceRequest),
            "{code:#x}"
        );
    }
    assert_eq!(
        bench.send(HOST, HOST_PROCESS, wire::GET_STATE, &PAD_0, 64),
        REFUSED(Refusal::InvalidDeviceRequest),
        "nor the readers' for the host"
    );
}

#[test]
fn only_one_privileged_host_feeds_a_pad() {
    let mut pad = XinputPad::new();
    let stranger = Opener {
        privileged: false,
        ..host_opener()
    };
    assert_eq!(pad.open(stranger), Err(Refusal::AccessDenied));
    assert_eq!(
        pad.open(game(GAME, GAME_PROCESS, Some(1))),
        Err(Refusal::NotConnected),
        "nobody reads a pad that isn't plugged"
    );
    pad.open(host_opener()).unwrap();
    let second = Opener {
        handle: 9,
        ..host_opener()
    };
    assert_eq!(pad.open(second), Err(Refusal::SharingViolation));
}

#[test]
fn the_host_plugs_once_and_takes_the_pad_with_it() {
    let mut bench = Bench::plugged(None);
    let again = PadIdentity {
        player: 1,
        session: Some(4),
    };
    assert_eq!(bench.plug(again), REFUSED(Refusal::InvalidDeviceRequest));
    bench.read(wire::GET_STATE, &PAD_0, 29);
    assert_eq!(bench.game(wire::WAIT_FOR_INPUT, &WAIT, 29), Answer::Park);

    assert!(bench.pad.close(HOST), "the pad is unplugged");
    let gone = REFUSED(Refusal::NotConnected);
    assert_eq!(bench.pad.wait_reply(GAME, &mut bench.reply), gone);
    assert_eq!(bench.game(wire::GET_STATE, &PAD_0, 29), gone);
    assert_eq!(bench.game(wire::WAIT_FOR_INPUT, &WAIT, 29), gone);
    // The reader still holds it, so nobody may make it another session's pad.
    assert_eq!(bench.pad.open(host_opener()), Err(Refusal::NotConnected));
    assert!(!bench.pad.close(HOST), "closed already");
}

#[test]
fn a_submit_before_the_plug_or_with_wrong_bytes_is_refused() {
    let mut pad = XinputPad::new();
    pad.open(host_opener()).unwrap();
    let mut bench = Bench {
        pad,
        reply: [0; MAX_REPLY],
    };
    assert_eq!(bench.submit(STATE), REFUSED(Refusal::NotConnected));
    let good = PadIdentity {
        player: 3,
        session: Some(2),
    }
    .to_bytes();
    let wrong = |at: usize, value: u8| {
        let mut bytes = good;
        bytes[at] = value;
        bytes
    };
    // Size, version, reserved, a fifth player, reserved, and the services' session.
    for bytes in [
        wrong(0, 17),
        wrong(4, 2),
        wrong(6, 1),
        wrong(8, 4),
        wrong(9, 1),
        wrong(12, 0),
    ] {
        let answer = bench.send(HOST, HOST_PROCESS, host::IOCTL_PLUG, &bytes, 0);
        assert_eq!(answer, REFUSED(Refusal::InvalidParameter), "{bytes:?}");
    }
    let answer = bench.send(HOST, HOST_PROCESS, host::IOCTL_PLUG, &good[..15], 0);
    assert_eq!(answer, REFUSED(Refusal::InvalidParameter));
    assert_eq!(
        bench.send(HOST, HOST_PROCESS, host::IOCTL_PLUG, &good, 0),
        Answer::Plugged
    );
    let mut submit = Submit::default().to_bytes();
    submit[20] = Battery::DISCONNECTED;
    assert_eq!(
        bench.send(HOST, HOST_PROCESS, host::IOCTL_SUBMIT, &submit, 0),
        REFUSED(Refusal::InvalidParameter)
    );
}

#[test]
fn a_pad_of_one_session_is_closed_to_every_other() {
    let mut bench = Bench::plugged(Some(3));
    for (session, privileged) in [
        (Some(1), false),
        (Some(1), true),
        // Services, and a program that hides who it is.
        (Some(0), true),
        (None, false),
    ] {
        let other = Opener {
            privileged,
            ..game(5, 500, session)
        };
        assert_eq!(bench.pad.open(other), Err(Refusal::AccessDenied));
    }
    bench.pad.open(game(5, 500, Some(3))).unwrap();
    // The host itself may live in any session.
    assert_eq!(bench.submit(STATE), Answer::Done(0));
    let info = bench.read(host::IOCTL_PAD_INFO, &[], 16);
    assert_eq!(PadIdentity::from_bytes(&info).unwrap().session, Some(3));
}

#[test]
fn a_handle_passed_to_another_process_is_worthless_on_a_private_pad() {
    let mut bench = Bench::plugged(Some(3));
    bench.read(wire::GET_STATE, &PAD_0, 29);
    let denied = REFUSED(Refusal::AccessDenied);
    for code in [
        wire::GET_INFORMATION,
        wire::GET_STATE,
        wire::SET_STATE,
        wire::WAIT_FOR_INPUT,
    ] {
        assert_eq!(bench.send(GAME, 201, code, &WAIT, 64), denied, "{code:#x}");
        assert_eq!(bench.send(GAME, 0, code, &WAIT, 64), denied, "{code:#x}");
    }
    assert_eq!(bench.game(wire::GET_STATE, &PAD_0, 29), Answer::Done(29));
    // The host's handle never works for anyone else, private pad or not.
    let mut open = Bench::plugged(None);
    let state = Submit::default().to_bytes();
    assert_eq!(open.send(HOST, 201, host::IOCTL_SUBMIT, &state, 0), denied);
    assert_eq!(
        open.send(GAME, 201, wire::GET_STATE, &PAD_0, 29),
        Answer::Done(29)
    );
}

#[test]
fn handles_are_limited_per_process_and_in_all() {
    let mut bench = Bench::plugged(None);
    let full = Err(Refusal::InsufficientResources);
    // The game has one already.
    for handle in 1..MAX_CLIENTS_PER_PROCESS {
        bench
            .pad
            .open(game(1000 + handle, GAME_PROCESS, None))
            .unwrap();
    }
    assert_eq!(bench.pad.open(game(999, GAME_PROCESS, None)), full);
    let mut open = MAX_CLIENTS_PER_PROCESS + 1;
    while open < MAX_CLIENTS {
        bench
            .pad
            .open(game(2000 + open, 5000 + open as u32, None))
            .unwrap();
        open += 1;
    }
    assert_eq!(bench.pad.open(game(999, 9999, None)), full);
    bench.pad.close(GAME);
    bench.pad.open(game(999, 9999, None)).unwrap();
    assert_eq!(
        bench.game(wire::GET_STATE, &PAD_0, 29),
        REFUSED(Refusal::AccessDenied),
        "a closed handle"
    );
}

#[test]
fn no_request_of_any_length_breaks_the_pad() {
    let codes = [
        wire::GET_INFORMATION,
        wire::GET_CAPABILITIES,
        wire::GET_LED_STATE,
        wire::GET_STATE,
        wire::SET_STATE,
        wire::WAIT_GUIDE_BUTTON,
        wire::GET_BATTERY,
        wire::POWER_DOWN,
        wire::GET_AUDIO_DEVICE,
        wire::GET_MANAGEMENT_DRIVER,
        wire::WAIT_SYSTEM_BUTTONS,
        wire::WAIT_FOR_INPUT,
        wire::GET_INFORMATION_EX,
        host::IOCTL_PLUG,
        host::IOCTL_SUBMIT,
        host::IOCTL_FEEDBACK,
        host::IOCTL_PAD_INFO,
    ];
    let mut bench = Bench::plugged(Some(3));
    // A small generator with a fixed seed: every run sends the same requests.
    let mut seed = 0x2405_1977_u32;
    let mut random = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..20_000 {
        let mut input = [0u8; 40];
        // Mostly small numbers, which get further than random ones.
        input.fill_with(|| (random() >> 16) as u8 & if random() & 1 == 0 { 3 } else { 0xFF });
        let input = &input[..random() as usize % 41];
        let room = random() as usize % 80;
        let code = codes[random() as usize % codes.len()];
        let (handle, process) = [
            (HOST, HOST_PROCESS),
            (GAME, GAME_PROCESS),
            (GAME, HOST_PROCESS),
            (77, 7),
        ][random() as usize % 4];
        bench.reply = [0xEE; MAX_REPLY];
        match bench.send(handle, process, code, input, room) {
            Answer::Done(len) => {
                assert!(len <= room && len <= MAX_REPLY);
                assert!(bench.reply[len..].iter().all(|&byte| byte == 0xEE));
                assert!(process == HOST_PROCESS || process == GAME_PROCESS);
            }
            Answer::Park => bench.pad.wait_ended(handle),
            Answer::Plugged => panic!("plugged twice"),
            Answer::Changed | Answer::Refused(_) => {}
        }
    }
    assert_eq!(bench.pad.session(), Some(3));
}
