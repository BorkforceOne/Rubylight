//! The graphics driver's own frame limit, which holds games where RTSS can't: it is missing, or
//! it did not take the stream's cap.
//!
//! Only NVIDIA's "Max Frame Rate" is used. It is a setting of the whole PC, not of one game, and
//! knows whole frames a second up to [`NVIDIA_MAX`]. RTSS stays the first choice, because it
//! holds fractions of a frame, changes under a running game and follows the display and the
//! graphics card's load ([`super::cap_suits_display`], [`super::queue_clamp_rate`]).
//!
//! AMD's Frame Rate Target Control is not used: it is a full-screen feature, as AMD says. Driver
//! 26.10.1 on an RX 7900 XT held only a program that filled a monitor. In a window, and anywhere
//! on the virtual display, where the automatic cap applies, the same program ran on at thousands
//! of frames a second while the driver reported the limit as set. Chill with its lowest and
//! highest rate the same held nothing (2026-12-24).
use super::{Policy, Rate};
use crate::encoder_gpu::is_amd;
use serde::Serialize;

/// The highest limit NVIDIA's driver stores (`FRL_FPS` in `NvApiDriverSettings.h`: 0 is off).
pub const NVIDIA_MAX: u32 = 1023;

/// The driver's limit for games that should run at `rate`, or `None` where it has none: the
/// nearest whole number. 59.94 becomes 60, and the game draws a picture more than the stream takes
/// every 17 seconds. Nightjar also announces rates such as 120.04 (a screen's exact one), which
/// becomes 120: the stream misses a picture every 25 seconds. Nobody sees either. Always rounding
/// one way would be a picture a second.
pub fn whole_fps(rate: Rate) -> Option<u32> {
    let fps = rate.0.saturating_add(500) / 1000;
    (1..=NVIDIA_MAX).contains(&fps).then_some(fps)
}

/// Whether NVIDIA's driver can hold this stream's games. `nvidia`: its settings are the ones the
/// host controls, which is the case where the stream's card is NVIDIA's, or where it is Intel's
/// beside an NVIDIA card (a laptop, whose games run on the NVIDIA card). `stream`: the maker of
/// the card the stream runs on now, which may have been chosen after the host started.
pub fn nvidia_holds_games(nvidia: bool, stream: Option<u32>) -> bool {
    nvidia && !stream.is_some_and(is_amd)
}

/// How RTSS stands for a stream that wants a cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rtss {
    /// Not installed, or not able to run here.
    Missing,
    /// It waits for somebody to sign in to Windows.
    WaitsForSignIn,
    /// It did not take the cap, and has the user's values back.
    Failed,
    /// It holds the cap, or did not say whether it does. A second limit beside it would make
    /// the pace uneven, so it stays alone.
    Owns,
}

impl Policy {
    /// Whether the driver may hold this stream's games ([`nvidia_holds_games`]).
    pub fn with_driver(mut self, holds_games: bool) -> Self {
        self.driver = holds_games;
        self
    }
    /// The limit the driver could hold for this stream. None for the base rate of Lossless
    /// Scaling: the driver would hold every program on the card, and so also the doubled
    /// pictures Lossless Scaling itself shows, at half of what the stream sends. Frames a game
    /// generates itself (DLSS) are part of what it shows, and the cap is the stream's full rate.
    pub fn driver_fps(&self) -> Option<u32> {
        (self.enabled && self.driver && !self.multiplied)
            .then(|| whole_fps(self.rate))
            .flatten()
    }
    /// The driver's limit to set now, with RTSS standing as `rtss`.
    pub fn driver_fallback(&self, rtss: Rtss) -> Option<u32> {
        match rtss {
            Rtss::Missing | Rtss::Failed => self.driver_fps(),
            Rtss::WaitsForSignIn | Rtss::Owns => None,
        }
    }
}

/// What became of the limit the driver was asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// The driver holds games to `fps`. `own`: that is the user's own limit, or one a device
    /// chose, which stays. 0 is their choice of no limit.
    Holds { fps: u32, own: bool },
    /// It could not be set.
    Failed(String),
}

/// What holds a stream's games to its rate, for the console.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Held {
    /// `rtss`, `nvidia`, `layer` (Linux) or `none`.
    pub by: &'static str,
    /// The limit in frames a second, where there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fps: Option<f64>,
    /// Why it is this one: `rtss_missing`, `rtss_failed`, `own_limit` (the user's own in the
    /// driver), `sign_in`, `display` (the display is too slow for the cap), `driver_failed`,
    /// `not_available` or nothing.
    #[serde(skip_serializing_if = "str::is_empty")]
    pub why: &'static str,
}
impl Held {
    pub fn by(by: &'static str, rate: Rate, why: &'static str) -> Self {
        Self {
            by,
            fps: Some(f64::from(rate.0) / 1000.),
            why,
        }
    }
    pub fn none(why: &'static str) -> Self {
        Self {
            by: "none",
            fps: None,
            why,
        }
    }
}

#[cfg(test)]
mod tests;
