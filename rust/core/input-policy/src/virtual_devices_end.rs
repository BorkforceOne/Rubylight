//! When the virtual mouse, touchpad and keyboard leave the PC again.
//!
//! Removing one takes it out of Windows' input stack, and a driver of another program that
//! filters the stack can take the whole PC down as that happens (#362). So none goes while the
//! end of the last stream still gives the graphics card and the displays back, none goes with
//! input it has just been sent, and never two at once.

use std::time::{Duration, Instant};

/// How long nobody uses any of them before the first goes: longer than the end of a stream takes
/// with the displays, and a device that comes back meanwhile finds them connected.
pub const IDLE: Duration = Duration::from_secs(15);
/// Between two of them.
pub const BETWEEN: Duration = Duration::from_secs(5);
/// Between two of them as the host ends, which has little time.
pub const BETWEEN_AT_HOST_END: Duration = Duration::from_millis(500);
/// A PC that still runs this long after the last removal has come through it.
pub const SURVIVED: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VirtualDevice {
    Mouse,
    Touchpad,
    Keyboard,
}
impl VirtualDevice {
    /// The order in which they go.
    pub const ORDER: [Self; 3] = [Self::Mouse, Self::Touchpad, Self::Keyboard];
    pub fn name(self) -> &'static str {
        match self {
            Self::Mouse => "virtual mouse",
            Self::Touchpad => "virtual touchpad",
            Self::Keyboard => "virtual keyboard",
        }
    }
}

/// What [`next`] decides on.
#[derive(Clone, Copy, Debug, Default)]
pub struct Connected {
    /// Since when nobody uses each device, in [`VirtualDevice::ORDER`]. None: it is used, or not
    /// connected.
    pub idle_since: [Option<Instant>; 3],
    /// When the last one was removed, until the PC is known to have come through it.
    pub removed: Option<Instant>,
    /// The host ends: what is still connected would go with it, all at once.
    pub host_ends: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Remove(VirtualDevice),
    /// The PC came through the removals so far.
    Survived,
    /// Nothing before this, unless a device is used or left meanwhile.
    Wait(Duration),
    Done,
}

pub fn next(now: Instant, connected: &Connected) -> Next {
    let Connected {
        idle_since,
        removed,
        host_ends,
    } = *connected;
    // The host's end cannot wait for it: the next start finds out.
    let survived = removed.filter(|_| !host_ends).map(|at| at + SURVIVED);
    if survived.is_some_and(|at| now >= at) {
        return Next::Survived;
    }
    let Some(device) = VirtualDevice::ORDER
        .into_iter()
        .zip(idle_since)
        .find_map(|(device, since)| since.map(|_| device))
    else {
        return survived.map_or(Next::Done, |at| Next::Wait(at - now));
    };
    let due = if host_ends {
        removed.map(|at| at + BETWEEN_AT_HOST_END)
    } else {
        let left = idle_since.into_iter().flatten().max();
        removed
            .map(|at| at + BETWEEN)
            .max(left.map(|since| since + IDLE))
    };
    match due.filter(|due| now < *due) {
        Some(due) => Next::Wait(survived.map_or(due, |at| at.min(due)) - now),
        None => Next::Remove(device),
    }
}

/// Whether a driver among the filters Windows puts on every mouse (the `UpperFilters` of its mouse
/// class) takes the PC down once a mouse is removed. On a real PC, `VBoxMouse.sys` of VirtualBox
/// Guest Additions did so at the end of every stream (#362). They belong inside a VirtualBox
/// machine, which `product`, the name the firmware gives this PC, tells: nothing changes there.
pub fn breaks_mouse_removal(mouse_filters: &[String], product: Option<&str>) -> bool {
    mouse_filters
        .iter()
        .any(|name| name.trim().eq_ignore_ascii_case("VBoxMouse"))
        && product.is_none_or(|name| !name.trim().eq_ignore_ascii_case("VirtualBox"))
}

#[cfg(test)]
mod tests;
