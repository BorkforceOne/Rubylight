//! The one way from a device's controller to its background game. The pad
//! belongs to the game's Windows session. Events pass under one lock with
//! the stream's [`Pass`], so none can land after the stream has ended.

use super::{
    play::{Lease, Pads, Pass, Stage},
    refusal::Refusal,
};
use butterpollo_input_policy::input::Input;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// How many random patterns the game's session has to read back.
const PATTERNS: usize = 3;
/// How far a pattern moves the sticks. A returning device proves its pad
/// while the game runs, so a pattern presses nothing and stays far inside
/// XInput's smallest dead zone, 7849.
const NUDGE: i16 = 2000;

/// What an Xbox 360 pad can say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub buttons: u16,
    pub triggers: [u8; 2],
    /// Left x, left y, right x, right y.
    pub sticks: [i16; 4],
}

/// The motors as the game set them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rumble {
    pub low: u16,
    pub high: u16,
}

/// A plugged pad that one Windows session keeps to itself. Dropping it
/// unplugs it.
pub trait PrivatePad: Send {
    /// False once the pad is gone.
    fn set(&mut self, state: State) -> bool;
    /// The motors, if they changed since the last call.
    fn rumble(&mut self) -> Option<Rumble>;
}

/// Makes the pad. It must be set up for its session before any program can
/// see it, and there is no version of it that every session can read.
pub trait Maker: Send {
    fn available(&self) -> Result<(), Refusal> {
        Ok(())
    }
    fn plug(&mut self, session: u32) -> Result<Box<dyn PrivatePad>, Refusal>;
}

/// Looks at controllers from inside the game's Windows session.
pub trait Witness: Send {
    /// Require that this session has exactly one controller, the private
    /// one, and keep watching. Returns the watch's number.
    fn watch(&mut self, at: Stage) -> Result<u64, Refusal>;
    /// Whether a program in this session reads exactly `state` now.
    fn reads(&mut self, at: Stage, state: State) -> Result<bool, Refusal>;
    /// Whether nothing changed since `watch` returned this number.
    fn unchanged(&mut self, watch: u64) -> bool;
}

/// For a version that can't make such a pad. Refuses before anything opens.
pub struct NoMaker;

impl Maker for NoMaker {
    fn available(&self) -> Result<(), Refusal> {
        Err(Refusal::NoPrivatePad)
    }
    fn plug(&mut self, _: u32) -> Result<Box<dyn PrivatePad>, Refusal> {
        Err(Refusal::NoPrivatePad)
    }
}

#[derive(Default)]
struct Inner {
    pad: Option<Box<dyn PrivatePad>>,
    stream: Option<(String, Pass)>,
    /// The device's number for the controller that plays.
    player: u16,
}

/// Shared with the thread that receives the device's input.
#[derive(Clone, Default)]
pub struct Port(Arc<Mutex<Inner>>);

impl Port {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `launch`'s stream may use the pad for as long as its pass holds.
    pub fn bind(&self, launch: &str, pass: Pass) {
        self.lock().stream = Some((launch.to_owned(), pass));
    }

    /// The device's first controller drives the pad. Everything else it
    /// sends has nowhere to go. False if the event was not delivered.
    pub fn input(&self, launch: &str, event: &Input) -> bool {
        let Some(state) = state_of(event) else {
            return false;
        };
        let mut inner = self.lock();
        let Inner {
            pad,
            stream,
            player,
        } = &mut *inner;
        let theirs = stream
            .as_ref()
            .is_some_and(|(owner, pass)| owner == launch && pass.holds());
        if theirs && let Input::Controller { id, .. } = event {
            *player = *id;
        }
        theirs && pad.as_mut().is_some_and(|pad| pad.set(state))
    }

    /// The device went quiet: let go, but keep its stream.
    pub fn quiet(&self, launch: &str) {
        let mut inner = self.lock();
        if inner
            .stream
            .as_ref()
            .is_some_and(|(owner, _)| owner == launch)
            && let Some(pad) = &mut inner.pad
        {
            pad.set(State::default());
        }
    }

    /// What the motors do now, if that changed, and for which controller
    /// of the device.
    pub fn rumble(&self, launch: &str) -> Option<(u16, Rumble)> {
        let mut inner = self.lock();
        let Inner {
            pad,
            stream,
            player,
        } = &mut *inner;
        stream
            .as_ref()
            .filter(|(owner, pass)| owner == launch && pass.holds())?;
        Some((*player, pad.as_mut()?.rumble()?))
    }

    fn set(&self, state: State) -> bool {
        self.lock().pad.as_mut().is_some_and(|pad| pad.set(state))
    }

    fn release(&self) {
        let mut inner = self.lock();
        inner.stream = None;
        if let Some(pad) = &mut inner.pad {
            pad.set(State::default());
        }
    }
}

/// `None` for anything but the device's first controller. The one that
/// leaves sends a last state, which lets go of everything.
fn state_of(event: &Input) -> Option<State> {
    let Input::Controller {
        id,
        active,
        buttons,
        left_trigger,
        right_trigger,
        sticks,
    } = event
    else {
        return None;
    };
    let first = active.trailing_zeros();
    if *active == 0 || u32::from(*id) < first {
        return Some(State::default());
    }
    (u32::from(*id) == first).then_some(State {
        // The low half is XInput's own layout. Paddles, touchpad and share
        // follow above it, and this pad has none.
        buttons: (*buttons & 0xffff) as u16,
        triggers: [*left_trigger, *right_trigger],
        sticks: *sticks,
    })
}

/// The pad of [`super::play::Plays`]: made here, proven by the witness.
pub struct Seat<M, W> {
    port: Port,
    maker: M,
    witness: W,
    pattern: Box<dyn FnMut() -> State + Send>,
}

impl<M: Maker, W: Witness> Seat<M, W> {
    pub fn new(maker: M, witness: W) -> Self {
        Self::with_patterns(maker, witness, Box::new(random))
    }

    fn with_patterns(maker: M, witness: W, pattern: Box<dyn FnMut() -> State + Send>) -> Self {
        Self {
            port: Port::default(),
            maker,
            witness,
            pattern,
        }
    }

    pub fn port(&self) -> Port {
        self.port.clone()
    }

    fn delivers(&mut self, at: Stage) -> Result<(), Refusal> {
        for _ in 0..PATTERNS {
            let state = (self.pattern)();
            if !self.port.set(state) || !self.witness.reads(at, state)? {
                return Err(Refusal::Controllers);
            }
        }
        Ok(())
    }
}

fn random() -> State {
    let nudge = || {
        // Never the resting position, which any idle pad would show.
        let way = if rand::random() { 1 } else { -1 };
        way * (rand::random::<u16>() % NUDGE as u16 + 1) as i16
    };
    State {
        sticks: [nudge(), nudge(), nudge(), nudge()],
        ..State::default()
    }
}

impl<M: Maker, W: Witness> Pads for Seat<M, W> {
    fn available(&self) -> Result<(), Refusal> {
        self.maker.available()
    }

    fn plug(&mut self, at: Stage) -> Result<(), Refusal> {
        // One at a time, and the old one goes first.
        self.unplug();
        let pad = self.maker.plug(at.session)?;
        self.port.lock().pad = Some(pad);
        Ok(())
    }

    /// A list of devices can miss one, so the session also has to read what
    /// the host just sent.
    fn prove(&mut self, at: Stage) -> Result<Lease, Refusal> {
        let watch = self.witness.watch(at)?;
        let delivered = self.delivers(at);
        self.port.release();
        delivered?;
        if !self.witness.reads(at, State::default())? || !self.witness.unchanged(watch) {
            return Err(Refusal::Controllers);
        }
        Ok(Lease::new(at, watch))
    }

    fn current(&mut self, lease: Lease) -> bool {
        self.port.lock().pad.is_some() && self.witness.unchanged(lease.id())
    }

    fn release(&mut self) {
        self.port.release();
    }

    fn unplug(&mut self) {
        self.port.release();
        self.port.lock().pad = None;
    }
}

#[cfg(test)]
mod tests;
