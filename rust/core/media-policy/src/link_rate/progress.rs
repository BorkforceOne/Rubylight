//! Receipt progress sampled by the client's existing 100 ms pings.
//! Only host times are compared. A slow reverse path can delay a ping, so
//! require regular pings, falling video progress and a sustained RTT rise.

use super::{Duration, Instant, LinkRate, types::RING};

#[derive(Clone, Copy)]
struct Sample {
    frame: u32,
    sent: Instant,
    ping: Instant,
    elevated: bool,
}

#[derive(Default)]
pub(super) struct Progress {
    samples: [Option<Sample>; 4],
}

impl LinkRate {
    pub(super) fn record_progress(&mut self, now: Instant, frame: Option<u32>) {
        let sample = frame.and_then(|frame| {
            Some(Sample {
                frame,
                sent: self.sent(frame)?.at?,
                ping: now,
                elevated: !self.queue_excess_now().is_zero(),
            })
        });
        let Some(progress) = &mut self.progress else {
            return;
        };
        let samples = &mut progress.samples;
        if sample.is_none()
            || samples[3].is_some_and(|last| {
                let gap = now.saturating_duration_since(last.ping);
                !(Duration::from_millis(60)..=Duration::from_millis(150)).contains(&gap)
                    || sample.is_some_and(|new| new.sent < last.sent)
            })
        {
            samples.fill(None);
        }
        samples.rotate_left(1);
        samples[3] = sample;
    }

    /// If the first step down left a full buffer, its RTT can look flat.
    /// Only a fresh ping that still puts video well behind can contradict it.
    pub(super) fn video_still_queued(&self, now: Instant) -> bool {
        let Some(last) = self.progress.as_ref().and_then(|p| p.samples[3]) else {
            return false;
        };
        now.saturating_duration_since(last.ping) <= Duration::from_millis(120)
            && self.rtt_floor().is_some_and(|floor| {
                last.ping.saturating_duration_since(last.sent) > floor + Duration::from_millis(120)
            })
    }

    /// The last three ping intervals' delivered video rate, in bits/s. Stalls,
    /// a route change to a higher flat RTT, a single delayed
    /// ping and catching up after a pause are not sustained overload.
    pub(super) fn progress_delivery(
        &self,
        now: Instant,
        busy: bool,
        period: Duration,
    ) -> Option<u64> {
        let [Some(first), Some(second), Some(prev), Some(last)] = self.progress.as_ref()?.samples
        else {
            return None;
        };
        let elapsed = last.ping.saturating_duration_since(first.ping);
        let advanced = last.sent.saturating_duration_since(first.sent);
        let age = |sample: Sample| sample.ping.saturating_duration_since(sample.sent);
        // During a radio pause, a capture restart or a stalled encoder the
        // last frame can be old without any evidence of the delivered rate.
        // Require pictures to keep arriving and falling further behind.
        let slowing = |a: Sample, b: Sample| b.sent > a.sent && age(b) > age(a) + period;
        let growing = slowing(first, second) && slowing(second, prev) && slowing(prev, last);
        if !growing
            || !busy
            || !prev.elevated
            || !last.elevated
            || self.queue_excess_now().is_zero()
            || now.saturating_duration_since(last.ping) > Duration::from_millis(120)
            || elapsed < Duration::from_millis(240)
            // The previous ping must already have been a whole ping
            // interval behind. A brief slowdown can catch up on the next.
            || age(prev) <= Duration::from_millis(100)
            || age(last) <= self.rtt_floor()? + Duration::from_millis(120) + period
            || advanced * 4 > elapsed * 3
            || !self.admits(Some(first.frame), now)
        {
            return None;
        }
        let frames = last.frame.wrapping_sub(first.frame);
        if frames >= RING as u32 {
            return None;
        }
        let mut bytes = 0u64;
        for offset in 1..=frames {
            bytes += u64::from(self.sent(first.frame.wrapping_add(offset))?.bytes);
        }
        Some((u128::from(bytes) * 8_000_000 / elapsed.as_micros()) as u64)
    }
}
