//! Carries out one screen change on the display worker, from the first look at Windows to the
//! answer, and back again when anything on the way fails.
//!
//! The order is fixed: prepare (nothing changes), close the capture, change the display once,
//! open the capture, wait for the first keyframe of the new desktop. Between two steps it asks
//! the mailbox whether the change still stands. Before the display changed, one that does not
//! is simply left. Afterwards the display goes back, with a picture as the proof again.
use super::desktop::{Change, Prepared};
use super::fence::{Closed, Fence};
use super::{After, Due, Reason, ScreenChanges, Size, Unproven};
use std::time::{Duration, Instant};

const PARK: Duration = Duration::from_millis(1000);
const PICTURE: Duration = Duration::from_millis(2000);
/// How long the streams have to let go of the capture. Longer costs the change, not the stream.
const PARK_BUDGET: Duration = if cfg!(test) {
    Duration::from_millis(300)
} else {
    PARK
};
/// From opening the capture to the first keyframe, on the way there and on the way back.
const PICTURE_BUDGET: Duration = if cfg!(test) {
    Duration::from_millis(500)
} else {
    PICTURE
};

/// The stream's display, as the worker changes it. Its locks are taken and given back within
/// each call, so a stream that ends or a device that joins meets a free display in between.
pub trait Display {
    /// Reserves the display for this change and checks it. On an error, and when it already
    /// has the size, nothing stays reserved.
    fn prepare(&mut self, to: Size) -> Result<Prepared, Reason>;
    /// Still this stream's own, with nobody asking to join. `Ineligible` when the stream shows
    /// something else in its place.
    fn is_ours(&mut self) -> Result<(), Reason>;
    /// Nobody changed the display since `prepare` ([`super::desktop::untouched`]).
    fn untouched(&mut self, change: &Change) -> Result<(), Reason>;
    fn apply(&mut self, change: &Change) -> Result<(), Reason>;
    fn restore(&mut self, change: &Change) -> Result<(), Reason>;
    /// Ends the reservation with the display as it was before the change. `unused` when the
    /// noted way back was never needed.
    fn leave(&mut self, change: &Change, unused: bool);
    /// Ends the reservation with the display at its new size, which counts from now on.
    fn keep(&mut self, change: &Change);
    /// Nobody can say what the display shows. Ends the reservation and leaves the display to
    /// the ordinary recovery.
    fn give_up(&mut self, change: &Change);
    /// Lets go of held touches and buttons, and takes none until [`Self::resume_input`].
    fn pause_input(&mut self);
    fn resume_input(&mut self);
    /// Called every few milliseconds while a step waits, to keep the display alive. True
    /// when the worker has to end: nothing waits any more.
    fn waiting(&self) -> bool;
}

/// Runs the changes that are due. When to look again, if something waits.
pub fn run(changes: &ScreenChanges, fence: &Fence, display: &mut impl Display) -> Option<Instant> {
    loop {
        match changes.due(Instant::now()) {
            Due::Nothing => return None,
            Due::At(at) => return Some(at),
            Due::Change(to) => carry_out(changes, fence, display, to),
        }
    }
}

/// Whether the change still stands: wanted by the client, and the display still the stream's.
fn stands(changes: &ScreenChanges, display: &mut impl Display) -> Result<(), Reason> {
    match changes.dropped() {
        Some(reason) => Err(reason),
        None => display.is_ours(),
    }
}

fn carry_out(changes: &ScreenChanges, fence: &Fence, display: &mut impl Display, to: Size) {
    let started = Instant::now();
    let change = match display.prepare(to) {
        Ok(Prepared::Ready(change)) => change,
        Ok(Prepared::There) => {
            let result = changes.dropped().map_or(Ok(()), Err);
            return changes.finish(Instant::now(), result, After::Shows(to), false);
        }
        Err(reason) => return changes.finish(Instant::now(), Err(reason), After::Unread, false),
    };
    let from = change.from.display.size;
    if let Err(reason) = stands(changes, display) {
        return leave(changes, display, &change, reason);
    }

    display.pause_input();
    let closed = fence.close();
    let parked = closed.wait_parked(Instant::now() + PARK_BUDGET, || {
        changes.dropped().is_some() || display.waiting()
    });
    let go = match stands(changes, display) {
        Ok(()) if !parked => Err(Reason::CaptureTimeout),
        Ok(()) => display.untouched(&change),
        dropped => dropped,
    };
    if let Err(reason) = go {
        drop(closed);
        display.resume_input();
        return leave(changes, display, &change, reason);
    }

    // The display may be different from here on, whatever `apply` returns.
    let applied = display.apply(&change).and_then(|()| {
        // Newer news is seen before anything opens for this size.
        stands(changes, display)
    });
    if let Err(reason) = applied {
        return go_back(changes, fence, display, &change, Some(closed), reason);
    }
    changes.await_picture(to);
    drop(closed);
    let deadline = Instant::now() + PICTURE_BUDGET;
    let done = changes
        .wait_picture(deadline, false, || display.waiting())
        .map_err(|why| match why {
            Unproven::Dropped(reason) => reason,
            Unproven::StreamEnded => Reason::OwnershipChanged,
            Unproven::NoPicture => Reason::CaptureTimeout,
            Unproven::NoKeyframe => Reason::EncoderFailed,
        })
        .and_then(|()| stands(changes, display))
        .and_then(|()| changes.commit(Instant::now(), to));
    if let Err(reason) = done {
        return go_back(changes, fence, display, &change, None, reason);
    }
    display.keep(&change);
    display.resume_input();
    tracing::info!(
        ?from,
        ?to,
        took_ms = started.elapsed().as_millis() as u64,
        "screen change: the display follows the device's screen"
    );
}

/// Drops a change that never reached the display.
fn leave(changes: &ScreenChanges, display: &mut impl Display, change: &Change, reason: Reason) {
    display.leave(change, true);
    let shows = After::Shows(change.from.display.size);
    changes.finish(Instant::now(), Err(reason), shows, false);
}

/// Puts the display back after it changed, or may have.
fn go_back(
    changes: &ScreenChanges,
    fence: &Fence,
    display: &mut impl Display,
    change: &Change,
    closed: Option<Closed<'_>>,
    reason: Reason,
) {
    let started = Instant::now();
    let from = change.from.display.size;
    changes.drop_running(reason);
    let closed = closed.unwrap_or_else(|| {
        let closed = fence.close();
        // The display goes back whether or not the capture went in time: one that meets the
        // change recovers from it as from any other.
        closed.wait_parked(Instant::now() + PARK_BUDGET, || {
            changes.has_ended() || display.waiting()
        });
        closed
    });
    let restored = display.restore(change);
    changes.await_picture(from);
    drop(closed);
    let proven = restored.is_ok()
        && match changes.wait_picture(Instant::now() + PICTURE_BUDGET, true, || display.waiting()) {
            // Without a stream there is no picture. What Windows shows has to do.
            Ok(()) | Err(Unproven::StreamEnded) => true,
            // Nor does one of this display come when another one is shown in its place.
            Err(_) => display.is_ours() == Err(Reason::Ineligible),
        };
    display.resume_input();
    tracing::warn!(?reason, proven, ?from, to = ?change.to, took_ms = started.elapsed().as_millis() as u64, "screen change: the display went back");
    let after = if proven {
        display.leave(change, false);
        After::Shows(from)
    } else {
        display.give_up(change);
        After::Lost
    };
    changes.finish(Instant::now(), Err(reason), after, true);
}

#[cfg(test)]
mod tests;
