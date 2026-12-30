//! When the packets of one audio pass may leave. A pass that read more than an ordinary one
//! (a hitch, a double delivery) catches up on the schedule the previous pass left behind: what is
//! already late goes at once, up to [`AT_ONCE`], and the rest keeps the packet interval.

use std::time::{Duration, Instant};

/// The most sound one pass sends back to back while catching up: four 5 ms packets. More would
/// overrun the 20 ms the audio haptics tap keeps, and come near the 30 ms of waiting sound past
/// which Moonlight clients throw packets away.
const AT_ONCE: Duration = Duration::from_millis(20);

/// A pass that spans more than this is not paced at all (longer only for
/// [`BurstSchedule::for_double_deliveries`]), and one whose newest packet is later than this behind
/// the schedule (a long stall, another device, a quiet endpoint) starts a new one.
const SPAN: Duration = Duration::from_millis(25);

/// The slots of an audio thread's packets, carried from pass to pass.
#[derive(Debug)]
pub struct BurstSchedule {
    /// The longest pass that is paced.
    span: Duration,
    /// The slot of the last packet of the last pass; the next one belongs an interval after it.
    last: Option<Instant>,
}

/// When each packet of one pass may leave.
#[derive(Clone, Copy, Debug)]
pub struct BurstPass {
    /// The pass's start and its first packet's slot, never after the start. None when the pass
    /// is not paced.
    paced: Option<(Instant, Instant)>,
    interval: Duration,
    /// How many packets may leave without waiting, however late they are.
    at_once: usize,
}

impl Default for BurstSchedule {
    fn default() -> Self {
        Self {
            span: SPAN,
            last: None,
        }
    }
}

impl BurstSchedule {
    /// For a source that hands over `delivery` of sound at a time, and two of them together as a
    /// matter of course: macOS cuts 20 ms out of a device's 21.3 ms periods, so every sixteenth
    /// period completes two. Sent at once, that much sound overruns a client's queue.
    pub fn for_double_deliveries(delivery: Duration) -> Self {
        Self {
            span: SPAN.max(delivery * 2),
            last: None,
        }
    }

    /// The pass at `now` that read `packets` packets of `interval` each. An ordinary pass of one
    /// or two is never delayed. No packet is sent later than `now` plus an interval for each
    /// packet before it in the same pass. An endpoint whose period is not a whole number of
    /// packets has some of them leave earlier than that in steady playback too.
    pub fn pass(&mut self, now: Instant, interval: Duration, packets: usize) -> BurstPass {
        let mut pass = BurstPass {
            paced: None,
            interval,
            at_once: packets,
        };
        if packets == 0 {
            return pass;
        }
        let span = interval.saturating_mul((packets - 1) as u32);
        if packets < 3 || span > self.span {
            self.last = Some(now);
            return pass;
        }
        let first = self
            .last
            .map(|last| last + interval)
            .filter(|&first| now.saturating_duration_since(first + span) <= SPAN)
            .map_or(now, |first| first.min(now));
        pass.paced = Some((now, first));
        // Two leave together in an ordinary pass too.
        pass.at_once = ((AT_ONCE.as_nanos() / interval.as_nanos().max(1)) as usize).max(2);
        // Not the caught-up slots: an endpoint that delivers this many every time keeps its even
        // spacing, and a drifting device clock cannot build up lateness.
        self.last = Some(now + span);
        pass
    }
}

impl BurstPass {
    /// When packet `index` may leave; None (or a time already past) is at once.
    pub fn send_at(&self, index: usize) -> Option<Instant> {
        let (start, first) = self.paced?;
        let slot = first + self.interval * index as u32;
        // Past the back-to-back limit, one interval each from the start of the pass.
        let waits = (index + 1).saturating_sub(self.at_once) as u32;
        Some(slot.max(start + self.interval * waits))
    }
}

#[cfg(test)]
mod tests;
