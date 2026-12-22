// Copyright (c) 2026 RamazanKara (https://github.com/RamazanKara/Rubylight)
// SPDX-License-Identifier: MIT

//! The private requests between the Rubylight host and its pad.
//!
//! The host opens the pad's own interface ([`super::HOST_INTERFACE_GUID`]), plugs the pad in
//! with [`IOCTL_PLUG`], and from then on submits states and asks for rumble. Before the plug no
//! game can find the pad; when the handle closes, the pad is unplugged.

use super::wire::{Battery, PadState};
use super::{MAX_PADS, READ, WRITE, ctl_code, u16_at, u32_at};

/// Version of these requests, apart from the VHF pads' own.
pub const PROTOCOL_VERSION: u16 = 1;

const UNKNOWN: u32 = 0x22;
/// [`PadIdentity`] in, nothing out. Once per handle.
pub const IOCTL_PLUG: u32 = ctl_code(UNKNOWN, READ | WRITE, 0x840);
/// [`Submit`] in, nothing out.
pub const IOCTL_SUBMIT: u32 = ctl_code(UNKNOWN, READ | WRITE, 0x841);
/// Nothing in, [`Feedback`] out.
pub const IOCTL_FEEDBACK: u32 = ctl_code(UNKNOWN, READ | WRITE, 0x842);
/// Nothing in, [`PadIdentity`] out. The one request of ours a reader may send, on the XInput
/// interface: whose pad this is. A device that doesn't know it is not a Rubylight pad.
pub const IOCTL_PAD_INFO: u32 = ctl_code(UNKNOWN, READ, 0x843);

const HEADER_LEN: usize = 8;

fn with_header<const N: usize>() -> [u8; N] {
    let mut out = [0; N];
    out[0..4].copy_from_slice(&(N as u32).to_le_bytes());
    out[4..6].copy_from_slice(&PROTOCOL_VERSION.to_le_bytes());
    out
}

/// `bytes` when they are exactly one message of `N` bytes in this version.
fn checked<const N: usize>(bytes: &[u8]) -> Option<&[u8; N]> {
    let bytes: &[u8; N] = bytes.try_into().ok()?;
    (u32_at(bytes, 0) as usize == N
        && u16_at(bytes, 4) == PROTOCOL_VERSION
        && u16_at(bytes, 6) == 0)
        .then_some(bytes)
}

/// Which pad this is and who may read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadIdentity {
    /// 0 to 3: the player light the pad starts with. XInput gives the real number.
    pub player: u8,
    /// The one Windows session whose programs may read the pad; `None` lets every session.
    pub session: Option<u32>,
}

impl PadIdentity {
    pub const LEN: usize = HEADER_LEN + 8;
    const EVERY_SESSION: u32 = u32::MAX;

    pub fn to_bytes(self) -> [u8; Self::LEN] {
        let mut out = with_header::<{ Self::LEN }>();
        out[8] = self.player;
        let session = self.session.unwrap_or(Self::EVERY_SESSION);
        out[12..16].copy_from_slice(&session.to_le_bytes());
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let bytes = checked::<{ Self::LEN }>(bytes)?;
        let session = u32_at(bytes, 12);
        // Session 0 holds the services: one of them could hand the input to any session.
        (bytes[8] < MAX_PADS && bytes[9..12] == [0; 3] && session != 0).then_some(Self {
            player: bytes[8],
            session: (session != Self::EVERY_SESSION).then_some(session),
        })
    }
}

/// A pad's whole state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Submit {
    pub state: PadState,
    pub battery: Battery,
}

impl Submit {
    pub const LEN: usize = HEADER_LEN + PadState::LEN + 4;

    pub fn to_bytes(self) -> [u8; Self::LEN] {
        let mut out = with_header::<{ Self::LEN }>();
        out[8..20].copy_from_slice(&self.state.to_bytes());
        out[20] = self.battery.kind;
        out[21] = self.battery.level;
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let bytes = checked::<{ Self::LEN }>(bytes)?;
        let battery = Battery {
            kind: bytes[20],
            level: bytes[21],
        };
        let state: &[u8; PadState::LEN] = bytes[8..20].try_into().ok()?;
        (battery.is_valid() && bytes[22..] == [0; 2]).then(|| Self {
            state: PadState::from_bytes(state),
            battery,
        })
    }
}

/// What games set on the pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Feedback {
    /// Goes up whenever a motor changes.
    pub sequence: u32,
    pub large_motor: u8,
    pub small_motor: u8,
    pub led: u8,
}

impl Feedback {
    pub const LEN: usize = HEADER_LEN + 8;

    pub fn to_bytes(self) -> [u8; Self::LEN] {
        let mut out = with_header::<{ Self::LEN }>();
        out[8..12].copy_from_slice(&self.sequence.to_le_bytes());
        out[12] = self.large_motor;
        out[13] = self.small_motor;
        out[14] = self.led;
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let bytes = checked::<{ Self::LEN }>(bytes)?;
        Some(Self {
            sequence: u32_at(bytes, 8),
            large_motor: bytes[12],
            small_motor: bytes[13],
            led: bytes[14],
        })
    }
}
