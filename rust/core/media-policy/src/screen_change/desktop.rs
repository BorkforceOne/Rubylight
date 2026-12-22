//! One change of a virtual display's size in Windows, step by step: look, check, note the way
//! back, set once, look again. [`Desktop`] is what it needs of Windows, so tests stand in.
use super::{Reason, Size};
use crate::topology::Position;
use anyhow::Result;

/// A display's place on the desktop and what it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub id: String,
    pub position: Position,
    pub size: Size,
    /// The refresh as Windows has it, a fraction of hertz.
    pub refresh: (u32, u32),
    pub primary: bool,
}

/// What Windows shows on the stream's display and beside it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub display: Placed,
    /// The pixels the display is driven with. Not `display.size` when Windows scales.
    pub active: Size,
    pub hdr: bool,
    /// The Windows scale in percent, when it can be read.
    pub scale: Option<u32>,
    /// Every other active display, in the order of their ids.
    pub others: Vec<Placed>,
}

/// What a change needs of Windows.
pub trait Desktop {
    fn look(&mut self) -> Result<Shown>;
    /// Whether Windows lists `size` at `refresh` for the display.
    fn lists(&mut self, size: Size, refresh: (u32, u32)) -> Result<bool>;
    /// Asks Windows whether it would take `size`, changing nothing.
    fn check(&mut self, from: &Shown, size: Size) -> Result<()>;
    /// Writes the way back to disk before the display changes.
    fn note_intent(&mut self, from: &Shown, size: Size) -> Result<()>;
    /// Writes what the display has now.
    fn note_result(&mut self, from: &Shown, size: Size) -> Result<()>;
    /// Sets `size` with everything else as in `from`. One call into Windows.
    fn set(&mut self, from: &Shown, size: Size) -> Result<()>;
    /// The scale the display should have at `size` when it showed `before`.
    fn scale_at(&mut self, size: Size, before: Option<u32>) -> Option<u32>;
    fn set_scale(&mut self, percent: u32) -> Result<()>;
}

/// A change that may go ahead: how the display was, and the size it gets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub from: Shown,
    pub to: Size,
}

/// What preparing a change came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prepared {
    /// The display has that size already.
    There,
    Ready(Box<Change>),
}

/// A refresh as Windows has it, in millihertz, rounded.
pub fn millihertz((numerator, denominator): (u32, u32)) -> u32 {
    let (numerator, denominator) = (u64::from(numerator), u64::from(denominator.max(1)));
    u32::try_from((numerator * 1000 + denominator / 2) / denominator).unwrap_or(u32::MAX)
}

fn failed(what: &str, reason: Reason) -> impl FnOnce(anyhow::Error) -> Reason {
    let what = what.to_owned();
    move |error| {
        tracing::warn!(error = %format!("{error:#}"), "screen change: {what}");
        reason
    }
}

/// Checks a change to `to` and notes the way back. The display is as it was, whatever this
/// returns.
pub fn prepare(desktop: &mut impl Desktop, to: Size) -> Result<Prepared, Reason> {
    let from = desktop
        .look()
        .map_err(failed("the display could not be read", Reason::Busy))?;
    if from.display.size == to && from.active == to {
        return Ok(Prepared::There);
    }
    if !keeps_neighbours(&from, to) {
        tracing::info!(
            ?to,
            "screen change: another display would have to move, so the display keeps its size"
        );
        return Err(Reason::Drift);
    }
    let listed = desktop
        .lists(to, from.display.refresh)
        .map_err(failed("Windows' mode list", Reason::UnavailableTiming))?;
    if !listed {
        tracing::info!(?to, refresh = ?from.display.refresh, "screen change: Windows does not list the size at the display's refresh");
        return Err(Reason::UnavailableTiming);
    }
    desktop
        .check(&from, to)
        .map_err(failed("Windows would not take it", Reason::WindowsRefused))?;
    desktop
        .note_intent(&from, to)
        .map_err(failed("the way back", Reason::JournalFailure))?;
    Ok(Prepared::Ready(Box::new(Change { from, to })))
}

/// Whether everything is still as [`prepare`] saw it. Somebody who changed the display in the
/// meantime keeps it that way.
pub fn untouched(desktop: &mut impl Desktop, change: &Change) -> Result<(), Reason> {
    match desktop.look() {
        Ok(now) if now == change.from => Ok(()),
        _ => Err(Reason::Drift),
    }
}

/// The change was dropped before the display changed: the noted way back goes.
pub fn withdraw(desktop: &mut impl Desktop, change: &Change) {
    if let Err(error) = desktop.note_result(&change.from, change.from.display.size) {
        tracing::warn!(error = %format!("{error:#}"), "screen change: the unused way back stays noted");
    }
}

/// Sets the new size once and checks everything about it. An error may leave the display in
/// any state: [`restore`] puts it back.
pub fn apply(desktop: &mut impl Desktop, change: &Change) -> Result<(), Reason> {
    let set = desktop.set(&change.from, change.to);
    if let Err(error) = &set {
        tracing::warn!(error = %format!("{error:#}"), to = ?change.to, "screen change: Windows refused the size");
    }
    // Windows can answer with an error and still have done it.
    let now = settle(desktop, &change.from, change.to)?;
    let from = &change.from;
    if (now.display.position, now.display.primary) != (from.display.position, from.display.primary)
        || now.others != from.others
    {
        tracing::warn!(
            ?from,
            ?now,
            "screen change: the desktop around the display changed"
        );
        return Err(Reason::Drift);
    }
    if let Err(error) = desktop.note_result(&change.from, change.to) {
        // The noted intent still leads back to the original after a crash.
        tracing::warn!(error = %format!("{error:#}"), "screen change: the new size was not noted");
    }
    Ok(())
}

/// Puts the display back as it was before the change, and proves it. What came, went or moved
/// beside it meanwhile is not this change's to undo: the stream's layout looks after that.
pub fn restore(desktop: &mut impl Desktop, change: &Change) -> Result<(), Reason> {
    let back = change.from.display.size;
    let already = desktop
        .look()
        .is_ok_and(|now| has(&now, &change.from, back, change.from.scale));
    if !already {
        // Going back is right even when it cannot be noted: the way back was, before the change.
        if let Err(error) = desktop.note_intent(&change.from, back) {
            tracing::warn!(error = %format!("{error:#}"), "screen change: the way back was not noted again");
        }
        if let Err(error) = desktop.set(&change.from, back) {
            tracing::warn!(error = %format!("{error:#}"), ?back, "screen change: Windows refused the earlier size");
        }
        settle(desktop, &change.from, back).map_err(|_| Reason::RollbackUnverified)?;
    }
    withdraw(desktop, change);
    Ok(())
}

/// Whether the display has `size` and `scale`, with the refresh and HDR it had in `from`.
fn has(now: &Shown, from: &Shown, size: Size, scale: Option<u32>) -> bool {
    has_mode(now, from, size) && now.hdr == from.hdr && (scale.is_none() || now.scale == scale)
}

fn has_mode(now: &Shown, from: &Shown, size: Size) -> bool {
    // Windows may write the same rate as another fraction.
    let same_rate = crate::display_policy::refresh_matches_exact(
        millihertz(from.display.refresh),
        millihertz(now.display.refresh),
    );
    now.display.size == size && now.active == size && same_rate
}

/// Reads back what a mode change came to, and sets the scale right, which Windows picks per
/// resolution.
fn settle(desktop: &mut impl Desktop, from: &Shown, size: Size) -> Result<Shown, Reason> {
    let look = |desktop: &mut _| {
        Desktop::look(desktop).map_err(failed("the change was not seen", Reason::WindowsRefused))
    };
    let mut now = look(desktop)?;
    if !has_mode(&now, from, size) {
        tracing::warn!(wanted = ?size, refresh = ?from.display.refresh, shown = ?now.display, active = ?now.active, "screen change: Windows shows another mode");
        return Err(Reason::WindowsRefused);
    }
    let scale = if size == from.display.size {
        from.scale
    } else {
        desktop.scale_at(size, from.scale)
    };
    if let Some(percent) = scale
        && now.scale != scale
    {
        desktop
            .set_scale(percent)
            .map_err(failed("the display's scale", Reason::Drift))?;
        now = look(desktop)?;
    }
    if !has(&now, from, size, scale) {
        tracing::warn!(before = ?from, ?now, "screen change: more than the size changed");
        return Err(Reason::Drift);
    }
    Ok(now)
}

/// Whether the desktop holds together around the display at its new size, with every other
/// display where it is: none covered, and none that only touched the old edge left alone.
fn keeps_neighbours(from: &Shown, to: Size) -> bool {
    let edges = |at: Position, (width, height): Size| {
        let (x, y) = (i64::from(at.x), i64::from(at.y));
        (x, y, x + i64::from(width), y + i64::from(height))
    };
    let old = edges(from.display.position, from.display.size);
    let new = edges(from.display.position, to);
    let overlap = |a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)| {
        a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
    };
    let touch = |a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)| {
        let across = a.0 < b.2 && b.0 < a.2;
        let along = a.1 < b.3 && b.1 < a.3;
        (along && (a.2 == b.0 || b.2 == a.0)) || (across && (a.3 == b.1 || b.3 == a.1))
    };
    from.others.iter().all(|other| {
        let other = edges(other.position, other.size);
        !overlap(new, other) && (touch(new, other) || !touch(old, other))
    })
}

#[cfg(test)]
mod tests;
