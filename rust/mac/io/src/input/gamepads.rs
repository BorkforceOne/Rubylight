//! Keep the shared controller worker API, refusing the driver before a thread starts.
use anyhow::{Result, bail};
use butterpollo_input_policy::{input::Input as Event, input_policy::Policy};
use butterpollo_session::{
    gamepad_thread::{Driver, Pads},
    session::Warnings,
};
use std::{convert::Infallible, io, sync::Arc, time::Duration};

pub type GamepadThread = butterpollo_session::gamepad_thread::GamepadThread<Gamepads>;
pub struct Gamepads(Infallible);
const UNAVAILABLE: &str = "Gamepad input isn't available on macOS yet";
impl Gamepads {
    pub fn open(_profile: u16) -> Result<Self> {
        bail!(UNAVAILABLE)
    }
    pub fn apply(&mut self, _event: &Event) -> Result<()> {
        match self.0 {}
    }
}
impl Driver for Gamepads {
    type Signal = Infallible;
    type Source = ();
    fn signal() -> io::Result<Self::Signal> {
        Err(io::Error::new(io::ErrorKind::Unsupported, UNAVAILABLE))
    }
    fn notify(signal: &Self::Signal) -> io::Result<()> {
        match *signal {}
    }
    fn sources(signal: &Self::Signal) -> Vec<Self::Source> {
        match *signal {}
    }
    fn wait(
        signal: &Self::Signal,
        _sources: &mut [Self::Source],
        _timeout: Option<Duration>,
    ) -> io::Result<()> {
        match *signal {}
    }
    fn open(profile: u16, _policy: Policy, _warnings: Arc<Warnings>) -> Result<Self> {
        Self::open(profile)
    }
    fn unavailable(_error: &anyhow::Error) -> String {
        UNAVAILABLE.into()
    }
}
impl Pads for Gamepads {
    fn apply(&mut self, event: &Event) -> Result<()> {
        Self::apply(self, event)
    }
    fn refresh(&mut self) -> Result<()> {
        match self.0 {}
    }
    fn feedback(&mut self) -> Vec<(u16, u16, Vec<u8>)> {
        match self.0 {}
    }
    fn motion_supported(&self, _id: u16) -> bool {
        false
    }
    fn plugged(&self) -> bool {
        false
    }
    fn release_all(&mut self) -> Result<()> {
        match self.0 {}
    }
}
