// Copyright (c) 2026 RamazanKara (https://github.com/RamazanKara/Rubylight)
// SPDX-License-Identifier: MIT

//! What XInput, Windows.Gaming.Input and GameInput send a pad, and the bytes they get back.
//!
//! Every reply starts with a two-byte version, except the state of version 1.0.

use super::{READ, WRITE, ctl_code};

/// `GUID_DEVINTERFACE_XUSB`, the interface class every XInput DLL looks for.
pub const INTERFACE_GUID: u128 = 0xEC87F1E3_C13B_4100_B5F7_8B84D54260CB;

const XUSB: u32 = 0x8000;
pub const GET_INFORMATION: u32 = ctl_code(XUSB, READ, 0x800);
pub const GET_CAPABILITIES: u32 = ctl_code(XUSB, READ | WRITE, 0x801);
pub const GET_LED_STATE: u32 = ctl_code(XUSB, READ | WRITE, 0x802);
pub const GET_STATE: u32 = ctl_code(XUSB, READ | WRITE, 0x803);
pub const SET_STATE: u32 = ctl_code(XUSB, WRITE, 0x804);
pub const WAIT_GUIDE_BUTTON: u32 = ctl_code(XUSB, READ | WRITE, 0x805);
pub const GET_BATTERY: u32 = ctl_code(XUSB, READ | WRITE, 0x806);
pub const POWER_DOWN: u32 = ctl_code(XUSB, WRITE, 0x807);
pub const GET_AUDIO_DEVICE: u32 = ctl_code(XUSB, READ | WRITE, 0x808);
pub const GET_MANAGEMENT_DRIVER: u32 = ctl_code(XUSB, READ, 0x8E0);
pub const WAIT_SYSTEM_BUTTONS: u32 = ctl_code(XUSB, READ | WRITE, 0x8E1);
pub const WAIT_FOR_INPUT: u32 = ctl_code(XUSB, READ | WRITE, 0x8EB);
pub const GET_INFORMATION_EX: u32 = ctl_code(XUSB, READ | WRITE, 0x8FF);

/// The version of the replies, 1.3 as today's `xusb22.sys` reports.
const VERSION: [u8; 2] = 0x0103u16.to_le_bytes();
/// The only version of a [`WAIT_FOR_INPUT`] request.
pub const WAIT_REQUEST_VERSION: u16 = 0x0102;

/// A wired Xbox 360 pad.
pub const VENDOR_ID: u16 = 0x045E;
pub const PRODUCT_ID: u16 = 0x028E;
const REVISION: u16 = 0x0110;

/// LED value for the first player; the next three follow it.
pub const LED_PLAYER_1: u8 = 6;
/// The highest LED pattern a pad knows.
pub const LED_LAST: u8 = 14;

/// [`SET_STATE`]'s last byte: what the request changes.
pub const SET_LED: u8 = 1;
pub const SET_MOTORS: u8 = 2;

/// The buttons a pad reports: XInput's fourteen and Guide.
pub const BUTTONS: u16 = 0xF7FF;
pub const GUIDE: u16 = 0x0400;

pub const INFORMATION_LEN: usize = 12;
/// All of the extended information that is known; callers offer more room.
pub const INFORMATION_EX_LEN: usize = 64;
pub const CAPABILITIES_1_1_LEN: usize = 24;
pub const CAPABILITIES_LEN: usize = 36;
pub const LED_STATE_LEN: usize = 3;
pub const BATTERY_LEN: usize = 4;
pub const STATE_1_0_LEN: usize = 20;
pub const STATE_LEN: usize = 29;

/// Buttons, triggers and sticks as `XINPUT_GAMEPAD` has them: up and right are positive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct PadState {
    pub buttons: u16,
    pub left_trigger: u8,
    pub right_trigger: u8,
    pub left_x: i16,
    pub left_y: i16,
    pub right_x: i16,
    pub right_y: i16,
}

impl PadState {
    pub const LEN: usize = 12;

    pub fn to_bytes(self) -> [u8; Self::LEN] {
        let mut out = [0; Self::LEN];
        out[0..2].copy_from_slice(&self.buttons.to_le_bytes());
        out[2] = self.left_trigger;
        out[3] = self.right_trigger;
        for (at, axis) in [self.left_x, self.left_y, self.right_x, self.right_y]
            .into_iter()
            .enumerate()
        {
            out[4 + at * 2..6 + at * 2].copy_from_slice(&axis.to_le_bytes());
        }
        out
    }

    /// `bytes` as [`Self::to_bytes`] wrote them; buttons no pad has are dropped.
    pub fn from_bytes(bytes: &[u8; Self::LEN]) -> Self {
        let axis = |at| super::u16_at(bytes, at).cast_signed();
        Self {
            buttons: super::u16_at(bytes, 0) & BUTTONS,
            left_trigger: bytes[2],
            right_trigger: bytes[3],
            left_x: axis(4),
            left_y: axis(6),
            right_x: axis(8),
            right_y: axis(10),
        }
    }
}

/// `XINPUT_BATTERY_INFORMATION`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub kind: u8,
    pub level: u8,
}

impl Battery {
    pub const DISCONNECTED: u8 = 0;
    pub const WIRED: u8 = 1;
    pub const ALKALINE: u8 = 2;
    pub const NIMH: u8 = 3;
    pub const UNKNOWN: u8 = 0xFF;
    pub const FULL: u8 = 3;

    pub const fn is_valid(self) -> bool {
        matches!(
            self.kind,
            Self::WIRED | Self::ALKALINE | Self::NIMH | Self::UNKNOWN
        ) && self.level <= Self::FULL
    }
}

impl Default for Battery {
    /// What a pad on a cable reports.
    fn default() -> Self {
        Self {
            kind: Self::WIRED,
            level: Self::FULL,
        }
    }
}

pub fn information() -> [u8; INFORMATION_LEN] {
    let mut out = [0; INFORMATION_LEN];
    out[0..2].copy_from_slice(&VERSION);
    // One pad on this device.
    out[2] = 1;
    out[8..10].copy_from_slice(&VENDOR_ID.to_le_bytes());
    out[10..12].copy_from_slice(&PRODUCT_ID.to_le_bytes());
    out
}

pub fn information_ex() -> [u8; INFORMATION_EX_LEN] {
    let mut out = [0; INFORMATION_EX_LEN];
    out[..INFORMATION_LEN].copy_from_slice(&information());
    out[3] = 1;
    out
}

/// What the pad can do, from the gamepad fields on: every button, 8-bit triggers, sticks in
/// steps of 64, both motors.
const GAMEPAD_CAPABILITIES: [u8; 20] = [
    0xFF, 0xF7, 0xFF, 0xFF, 0xC0, 0xFF, 0xC0, 0xFF, 0xC0, 0xFF, 0xC0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
    0x00, 0x00, 0xFF, 0xFF,
];
/// `XINPUT_DEVTYPE_GAMEPAD` and `XINPUT_DEVSUBTYPE_GAMEPAD`.
const GAMEPAD: [u8; 2] = [1, 1];

pub fn capabilities_1_1() -> [u8; CAPABILITIES_1_1_LEN] {
    let mut out = [0; CAPABILITIES_1_1_LEN];
    out[0..2].copy_from_slice(&VERSION);
    out[2..4].copy_from_slice(&GAMEPAD);
    out[4..].copy_from_slice(&GAMEPAD_CAPABILITIES);
    out
}

/// The capabilities of version 1.2 and later, which also name the USB device. `player` tells
/// two pads apart.
pub fn capabilities(player: u8) -> [u8; CAPABILITIES_LEN] {
    let mut out = [0; CAPABILITIES_LEN];
    out[0..2].copy_from_slice(&VERSION);
    out[2..4].copy_from_slice(&GAMEPAD);
    // A wired pad's flags: headset and plug-in sockets.
    out[4..6].copy_from_slice(&0x000Cu16.to_le_bytes());
    out[6..8].copy_from_slice(&VENDOR_ID.to_le_bytes());
    out[8..10].copy_from_slice(&PRODUCT_ID.to_le_bytes());
    out[10..12].copy_from_slice(&REVISION.to_le_bytes());
    out[12..16].copy_from_slice(&u32::from(player).to_le_bytes());
    out[16..].copy_from_slice(&GAMEPAD_CAPABILITIES);
    out
}

pub fn led_state(led: u8) -> [u8; LED_STATE_LEN] {
    [0, 0, led]
}

pub fn battery(battery: Battery) -> [u8; BATTERY_LEN] {
    [0, 0, battery.kind, battery.level]
}

/// The reply to [`GET_STATE`], and to a [`WAIT_FOR_INPUT`] once something changed.
pub fn state(packet: u32, pad: PadState) -> [u8; STATE_LEN] {
    let mut out = [0; STATE_LEN];
    out[0..2].copy_from_slice(&VERSION);
    // Connected, pad 0, no headset.
    out[2] = 1;
    out[4] = 0xFF;
    out[5..9].copy_from_slice(&packet.to_le_bytes());
    // The pad's own report: type 0, 20 bytes. Windows.Gaming.Input skips a state without it.
    out[10] = 0x14;
    out[11..11 + PadState::LEN].copy_from_slice(&pad.to_bytes());
    out
}

/// The state as version 1.0 asks for it, with a one-byte request.
pub fn state_1_0(packet: u32, pad: PadState) -> [u8; STATE_1_0_LEN] {
    let mut out = [0; STATE_1_0_LEN];
    out[0] = 1;
    out[2] = 0xFF;
    out[3..7].copy_from_slice(&packet.to_le_bytes());
    out[8..].copy_from_slice(&pad.to_bytes());
    out
}

/// The answer to a wait that asks whether its process has the input: always yes.
pub fn focus_state() -> [u8; STATE_LEN] {
    let mut out = [0; STATE_LEN];
    out[0..2].copy_from_slice(&VERSION);
    out[2] = 3;
    out
}
