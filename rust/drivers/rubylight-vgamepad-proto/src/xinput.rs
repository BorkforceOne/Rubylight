// Copyright (c) 2026 RamazanKara (https://github.com/RamazanKara/Rubylight)
// SPDX-License-Identifier: MIT
//
// Written for Rubylight. The interface class, its control codes and the byte layouts are facts
// documented by HIDMaestro (docs/INTERNALS.md, driver/companion.c), Punktfunk (pf-xusb),
// Musa.Veil (Veil.System.Device.Xusb.h) and XInputHooker (XUSB.h), all MIT; see NOTICE.

//! An Xbox 360 pad that answers XInput itself, without Windows' own Xbox drivers and
//! their focus rule (#224).
//!
//! `XInputGetState` and its relatives look for devices of one interface class and send them
//! fixed control codes. This module is everything about answering them that is not Windows:
//! [`wire`] has the codes and bytes games send and get, [`host`] the private requests the
//! Rubylight host feeds the pad with, and [`pad`] the state machine that decides who may ask
//! what. The driver's `xinput.rs` only moves requests in and out of it.

pub mod host;
pub mod pad;
#[cfg(test)]
mod tests;
pub mod wire;

/// Hardware ID of a pad's software device, matched by `rubylight_vgamepad.inf`.
pub const HARDWARE_ID: &str = "Rubylight\\XInputPad";

/// The private interface the host opens to feed a pad. Only SYSTEM and administrators get in.
pub const HOST_INTERFACE_GUID: u128 = 0x5d0f7c36_8a1e_4b7d_9c52_c4b1e07a2f64;

/// The container ID of a player's pad. Each needs one of its own: `xinput1_4` takes a device
/// with the "none" container `{00000000-0000-0000-FFFF-FFFFFFFFFFFF}`, which Windows gives
/// root-enumerated devices, for an embedded one and keeps it off the first player number.
pub const fn container_id(player: u8) -> u128 {
    0x2c8e51b4_d3f9_47a6_b1c8_90e4a75d3b00 | player as u128
}

/// XInput has four player numbers, so a fifth pad would be invisible.
pub const MAX_PADS: u8 = 4;

/// Why a request is refused, as the NTSTATUS the caller gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Refusal {
    InvalidParameter = 0xC000_000Du32 as i32,
    /// A code this device does not know, or one from the other side's list.
    InvalidDeviceRequest = 0xC000_0010u32 as i32,
    AccessDenied = 0xC000_0022u32 as i32,
    BufferTooSmall = 0xC000_0023u32 as i32,
    /// The pad already has a host.
    SharingViolation = 0xC000_0043u32 as i32,
    InsufficientResources = 0xC000_009Au32 as i32,
    /// No host feeds the pad: XInput reports it as unplugged.
    NotConnected = 0xC000_009Du32 as i32,
}

impl Refusal {
    pub const fn ntstatus(self) -> i32 {
        self as i32
    }
}

const fn ctl_code(device: u32, access: u32, function: u32) -> u32 {
    // METHOD_BUFFERED is 0.
    (device << 16) | (access << 14) | (function << 2)
}
const READ: u32 = 1;
const WRITE: u32 = 2;

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}
