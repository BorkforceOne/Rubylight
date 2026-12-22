// Copyright (c) 2026 RamazanKara (https://github.com/RamazanKara/Rubylight)
// SPDX-License-Identifier: MIT

//! One pad: who has it open, what they may ask, and the answers.
//!
//! Every byte a program sends arrives here first, so nothing in this file trusts a length, a pad
//! number or a handle. All tables have a fixed size.

use super::host::{self, Feedback, PadIdentity, Submit};
use super::wire::{self, Battery, PadState};
use super::{Refusal, u16_at};

/// An open file, as the driver names it.
pub type Handle = usize;

/// Programs that may have the pad open at once.
pub const MAX_CLIENTS: usize = 128;
/// How many of those may belong to one process. A game that loads several input libraries
/// needs a handful.
pub const MAX_CLIENTS_PER_PROCESS: usize = 16;
/// Waits one open file may leave parked. Windows' own libraries keep one.
pub const MAX_WAITS_PER_CLIENT: u8 = 4;
/// Room for the largest reply.
pub const MAX_REPLY: usize = wire::INFORMATION_EX_LEN;

/// Which of the device's two interfaces was opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// The Rubylight host, which feeds the pad.
    Host,
    /// Anyone who reads it through XInput.
    Reader,
}

/// A program opening the device, as Windows vouches for it.
#[derive(Clone, Copy, Debug)]
pub struct Opener {
    pub handle: Handle,
    pub process: u32,
    pub side: Side,
    /// Its token is SYSTEM's or an elevated administrator's.
    pub privileged: bool,
    /// The Windows session in its token; `None` when it can't be told.
    pub session: Option<u32>,
}

/// One control request.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub handle: Handle,
    /// The process that sent this request, not the one that opened the handle.
    pub process: u32,
    pub code: u32,
    pub input: &'a [u8],
    /// How many bytes the caller has room for.
    pub output_len: usize,
}

/// What the driver does with a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Complete it with this many bytes of the reply buffer.
    Done(usize),
    /// Keep it until the state changes, then answer with [`XinputPad::wait_reply`].
    Park,
    /// Complete it, then let games find the pad.
    Plugged,
    /// Complete it, then answer the parked waits.
    Changed,
    Refused(Refusal),
}

#[derive(Clone, Copy, Debug)]
struct Client {
    handle: Handle,
    process: u32,
    side: Side,
    /// The packet this reader got last.
    seen: Option<u32>,
    waits: u8,
}

/// The pad behind one device.
#[derive(Debug)]
pub struct XinputPad {
    /// `None` until the host plugs the pad in, and again once it is gone.
    identity: Option<PadIdentity>,
    /// The host has left. A pad has one host in its life: a second could give readers that are
    /// still here a pad of another session.
    gone: bool,
    clients: [Option<Client>; MAX_CLIENTS],
    state: PadState,
    battery: Battery,
    /// Goes up with every change, as a real pad's number does with every report.
    packet: u32,
    feedback: Feedback,
    /// Who started the motors.
    rumbler: Handle,
}

impl Default for XinputPad {
    fn default() -> Self {
        Self::new()
    }
}

impl XinputPad {
    pub const fn new() -> Self {
        Self {
            identity: None,
            gone: false,
            clients: [None; MAX_CLIENTS],
            state: PadState {
                buttons: 0,
                left_trigger: 0,
                right_trigger: 0,
                left_x: 0,
                left_y: 0,
                right_x: 0,
                right_y: 0,
            },
            battery: Battery {
                kind: Battery::WIRED,
                level: Battery::FULL,
            },
            packet: 0,
            feedback: Feedback {
                sequence: 0,
                large_motor: 0,
                small_motor: 0,
                led: 0,
            },
            rumbler: 0,
        }
    }

    /// The session the pad belongs to. A reader's own session matters only then, so the driver
    /// doesn't ask for it otherwise.
    pub fn session(&self) -> Option<u32> {
        self.identity.and_then(|identity| identity.session)
    }

    fn client(&mut self, handle: Handle) -> Option<&mut Client> {
        self.clients
            .iter_mut()
            .flatten()
            .find(|client| client.handle == handle)
    }

    /// Lets a program in, or says why not.
    pub fn open(&mut self, opener: Opener) -> Result<(), Refusal> {
        match opener.side {
            Side::Host => {
                if !opener.privileged {
                    return Err(Refusal::AccessDenied);
                }
                if self.gone {
                    return Err(Refusal::NotConnected);
                }
                if self.clients.iter().flatten().any(|c| c.side == Side::Host) {
                    return Err(Refusal::SharingViolation);
                }
            }
            Side::Reader => {
                let identity = self.identity.ok_or(Refusal::NotConnected)?;
                // An unknown session is a wrong one.
                if identity.session.is_some() && identity.session != opener.session {
                    return Err(Refusal::AccessDenied);
                }
                let same_process = |c: &&Client| c.process == opener.process;
                if self.clients.iter().flatten().filter(same_process).count()
                    >= MAX_CLIENTS_PER_PROCESS
                {
                    return Err(Refusal::InsufficientResources);
                }
            }
        }
        let free = self
            .clients
            .iter_mut()
            .find(|slot| slot.is_none())
            .ok_or(Refusal::InsufficientResources)?;
        *free = Some(Client {
            handle: opener.handle,
            process: opener.process,
            side: opener.side,
            seen: None,
            waits: 0,
        });
        Ok(())
    }

    /// Forgets a closed handle. Returns whether that was the host, which unplugs the pad: the
    /// driver then hides it and answers the parked waits. Motors stop with whoever ran them.
    pub fn close(&mut self, handle: Handle) -> bool {
        let Some(slot) = self
            .clients
            .iter_mut()
            .find(|slot| slot.is_some_and(|client| client.handle == handle))
        else {
            return false;
        };
        let host = slot.is_some_and(|client| client.side == Side::Host);
        *slot = None;
        if host {
            self.identity = None;
            self.gone = true;
        } else if self.rumbler == handle {
            self.rumble(0, 0, 0);
        }
        host
    }

    /// Answers one request, with the bytes of [`Answer::Done`] in `reply`.
    pub fn request(&mut self, request: Request<'_>, reply: &mut [u8; MAX_REPLY]) -> Answer {
        self.answer(request, reply).unwrap_or_else(Answer::Refused)
    }

    fn answer(
        &mut self,
        request: Request<'_>,
        reply: &mut [u8; MAX_REPLY],
    ) -> Result<Answer, Refusal> {
        let private = self.session().is_some();
        let client = self.client(request.handle).ok_or(Refusal::AccessDenied)?;
        let side = client.side;
        // A handle that was passed on: its new owner never went through `open`.
        if client.process != request.process && (private || side == Side::Host) {
            return Err(Refusal::AccessDenied);
        }
        match side {
            Side::Host => self.answer_host(request, reply),
            Side::Reader => self.answer_reader(request, reply),
        }
    }

    fn answer_host(
        &mut self,
        request: Request<'_>,
        reply: &mut [u8; MAX_REPLY],
    ) -> Result<Answer, Refusal> {
        match request.code {
            host::IOCTL_PLUG => {
                let identity =
                    PadIdentity::from_bytes(request.input).ok_or(Refusal::InvalidParameter)?;
                // Whose pad it is never changes.
                if self.identity.is_some() {
                    return Err(Refusal::InvalidDeviceRequest);
                }
                self.identity = Some(identity);
                self.state = PadState::default();
                self.battery = Battery::default();
                self.packet = self.packet.wrapping_add(1);
                self.feedback.led = wire::LED_PLAYER_1 + identity.player;
                Ok(Answer::Plugged)
            }
            host::IOCTL_SUBMIT => {
                let submit = Submit::from_bytes(request.input).ok_or(Refusal::InvalidParameter)?;
                if self.identity.is_none() {
                    return Err(Refusal::NotConnected);
                }
                self.battery = submit.battery;
                if submit.state == self.state {
                    return Ok(Answer::Done(0));
                }
                self.state = submit.state;
                self.packet = self.packet.wrapping_add(1);
                let waiting = self.clients.iter().flatten().any(|client| client.waits > 0);
                Ok(if waiting {
                    Answer::Changed
                } else {
                    Answer::Done(0)
                })
            }
            host::IOCTL_FEEDBACK => fill(reply, request.output_len, &self.feedback.to_bytes()),
            _ => Err(Refusal::InvalidDeviceRequest),
        }
    }

    fn answer_reader(
        &mut self,
        request: Request<'_>,
        reply: &mut [u8; MAX_REPLY],
    ) -> Result<Answer, Refusal> {
        let identity = self.identity.ok_or(Refusal::NotConnected)?;
        let (input, room) = (request.input, request.output_len);
        match request.code {
            wire::GET_INFORMATION => fill(reply, room, &wire::information()),
            wire::GET_INFORMATION_EX => {
                let bytes = wire::information_ex();
                fill(reply, room, &bytes[..room.min(bytes.len())])
            }
            wire::GET_MANAGEMENT_DRIVER => Ok(Answer::Done(0)),
            wire::GET_CAPABILITIES => {
                only_pad(input)?;
                if room < wire::CAPABILITIES_LEN {
                    fill(reply, room, &wire::capabilities_1_1())
                } else {
                    fill(reply, room, &wire::capabilities(identity.player))
                }
            }
            wire::GET_LED_STATE => {
                only_pad(input)?;
                fill(reply, room, &wire::led_state(self.feedback.led))
            }
            wire::GET_BATTERY => {
                only_pad(input)?;
                // Byte 3 asks for the gamepad (0) or its headset (1), which it doesn't have.
                let battery = match input.get(3) {
                    None | Some(0) => self.battery,
                    Some(1) => Battery {
                        kind: Battery::DISCONNECTED,
                        level: 0,
                    },
                    Some(_) => return Err(Refusal::InvalidParameter),
                };
                fill(reply, room, &wire::battery(battery))
            }
            wire::GET_STATE => {
                only_pad(input)?;
                let (packet, state) = (self.packet, self.state);
                let answer = if input.len() == 1 {
                    fill(reply, room, &wire::state_1_0(packet, state))?
                } else {
                    fill(reply, room, &wire::state(packet, state))?
                };
                self.saw(request.handle);
                Ok(answer)
            }
            wire::SET_STATE => {
                let &[pad, led, large, small, change, ..] = input else {
                    return Err(Refusal::InvalidParameter);
                };
                let new_led = change & wire::SET_LED != 0;
                if pad != 0 || (new_led && led > wire::LED_LAST) {
                    return Err(Refusal::InvalidParameter);
                }
                if new_led {
                    self.feedback.led = led;
                }
                if change & wire::SET_MOTORS != 0 {
                    self.rumble(large, small, request.handle);
                }
                Ok(Answer::Done(0))
            }
            wire::WAIT_FOR_INPUT => self.wait(request, reply),
            host::IOCTL_PAD_INFO => fill(reply, room, &identity.to_bytes()),
            // A wired pad has no power switch and no headset. XInput polls the state when it
            // can't wait for the Guide button.
            _ => Err(Refusal::InvalidDeviceRequest),
        }
    }

    fn wait(
        &mut self,
        request: Request<'_>,
        reply: &mut [u8; MAX_REPLY],
    ) -> Result<Answer, Refusal> {
        let &[low, high, pad, focus, ..] = request.input else {
            return Err(Refusal::InvalidParameter);
        };
        if u16::from_le_bytes([low, high]) != wire::WAIT_REQUEST_VERSION
            || pad != 0
            || request.output_len < wire::STATE_LEN
        {
            return Err(Refusal::InvalidParameter);
        }
        // Whether the program has the input: here it always does.
        if focus == 2 {
            return fill(reply, request.output_len, &wire::focus_state());
        }
        let packet = self.packet;
        let client = self.client(request.handle).ok_or(Refusal::AccessDenied)?;
        // A reader that was away while the state changed gets it now, not with the next change.
        if client.seen != Some(packet) {
            client.seen = Some(packet);
            return fill(reply, request.output_len, &wire::state(packet, self.state));
        }
        if client.waits >= MAX_WAITS_PER_CLIENT {
            return Err(Refusal::InsufficientResources);
        }
        client.waits += 1;
        Ok(Answer::Park)
    }

    /// Answers a wait of `handle` that was parked: the state, or that the pad is gone.
    pub fn wait_reply(&mut self, handle: Handle, reply: &mut [u8; MAX_REPLY]) -> Answer {
        self.wait_ended(handle);
        if self.identity.is_none() {
            return Answer::Refused(Refusal::NotConnected);
        }
        self.saw(handle);
        fill(
            reply,
            wire::STATE_LEN,
            &wire::state(self.packet, self.state),
        )
        .unwrap_or_else(Answer::Refused)
    }

    /// A parked wait of `handle` ended without an answer: cancelled, or never parked after all.
    pub fn wait_ended(&mut self, handle: Handle) {
        if let Some(client) = self.client(handle) {
            client.waits = client.waits.saturating_sub(1);
        }
    }

    fn saw(&mut self, handle: Handle) {
        let packet = self.packet;
        if let Some(client) = self.client(handle) {
            client.seen = Some(packet);
        }
    }

    fn rumble(&mut self, large: u8, small: u8, by: Handle) {
        self.rumbler = if large | small == 0 { 0 } else { by };
        if (self.feedback.large_motor, self.feedback.small_motor) != (large, small) {
            self.feedback.large_motor = large;
            self.feedback.small_motor = small;
            self.feedback.sequence = self.feedback.sequence.wrapping_add(1);
        }
    }
}

/// A device has one pad, number 0. Requests name it after their version, or alone in 1.0; one
/// too short for either names none.
fn only_pad(input: &[u8]) -> Result<(), Refusal> {
    let pad = match input.len() {
        1 => input[0],
        0 | 2 => 0,
        _ => input[2],
    };
    if pad == 0 {
        Ok(())
    } else {
        Err(Refusal::InvalidParameter)
    }
}

fn fill(reply: &mut [u8; MAX_REPLY], room: usize, bytes: &[u8]) -> Result<Answer, Refusal> {
    if room < bytes.len() {
        return Err(Refusal::BufferTooSmall);
    }
    reply[..bytes.len()].copy_from_slice(bytes);
    Ok(Answer::Done(bytes.len()))
}
