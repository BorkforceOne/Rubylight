//! Game audio fails before opening a capture device on macOS.

use crate::state::{Session, Shared};
use anyhow::Result;
use butterpollo_config::config::Config;
use butterpollo_win_io::audio::Loopback;
use std::sync::Arc;

pub(super) enum GameAudio {}

impl GameAudio {
    pub fn start(_: Shared, _: Arc<Session>, _: Config) -> Result<Self> {
        anyhow::bail!("Game audio capture isn't available on macOS yet.")
    }

    pub fn update(&mut self, _: &Session, _: &mut Option<Loopback>, _: &mut dyn FnMut(Loopback)) {
        match *self {}
    }
}

pub(in crate::stream) fn moves_game_sound(_: &Config, _: bool) -> bool {
    false
}

pub(in crate::stream) fn routable(_: u32) -> bool {
    false
}
