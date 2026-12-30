//! Shared by the host console, launch refusals and the player.
pub const STOPPED: &str =
    "AMD video stopped responding. Choose Try again on Home. If it stays paused, restart the PC.";
pub const BUSY: &str =
    "Another copy of Rubylight is using AMD video. Close it and choose Try again on Home.";
pub const MEMORY: &str = "AMD could not encode the first picture directly. The same encoder now reads pictures from system memory.";
pub const UNSUPPORTED: &str = "This AMD card cannot encode the requested video. Choose another codec or a smaller resolution.";
