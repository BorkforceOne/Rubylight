//! Probe confirmation, upward rate probing, learned-ceiling retries, and recovery to Full.

use std::time::{Duration, Instant};

use super::{Change, ChangeKind, Evidence, LinkRate, State, types::*};

impl LinkRate {
    /// How long a step from `from` to `rate` must stay clean. On a path that
    /// has shown no queue, [`CONFIRM_AFTER`]. Behind a deep buffer an
    /// overshoot fills the queue slowly and loses nothing for seconds (the
    /// 2026-11-17 path held 270 ms): the step waits as long as its overshoot
    /// would take to fill the deepest queue this path has shown, up to
    /// [`CONFIRM_MAX`].
    fn confirm_window(&self, from: u64, rate: u64) -> Duration {
        if self.queue_peak.is_zero() || rate <= from {
            return CONFIRM_AFTER;
        }
        let fill = self.queue_peak.mul_f64(rate as f64 / (rate - from) as f64);
        fill.clamp(CONFIRM_AFTER, CONFIRM_MAX)
    }

    /// Do not count time across an interruption, even one between evaluations.
    pub(super) fn reset_confirmation(&mut self) {
        for step in self.pending.iter_mut().flatten() {
            step.clean_since = None;
        }
        self.verification_rise = None;
        self.at_ceiling = None;
        self.near_bad = None;
    }

    /// The congestion decision follows the link tick. If it prevented a
    /// brand new probe from ever running, withdraw that proposal from the
    /// combined limit too. A step already sent may restart from zero.
    pub fn cap_probe(&mut self, now: Instant, fec: usize, period: Duration) -> Option<u32> {
        self.reset_confirmation();
        self.flat_rtt = None;
        // First re-establish clean traffic at the restored rate. Keep a
        // longer hold if a previous failure imposed one.
        let wait = now + CONFIRM_AFTER;
        self.next_probe = Some(self.next_probe.map_or(wait, |at| at.max(wait)));
        let from = self.probe_from.take()?;
        if let Some(slot) = self.pending.iter_mut().rfind(|slot| slot.is_some()) {
            *slot = None;
        }
        self.current = from;
        Some(self.encoder_kbps(fec, period))
    }

    /// One uncovered loss invalidates a tentative floor. During a measured
    /// start a half-second rise is enough to withdraw the last proposal,
    /// not to learn a permanent bottleneck from one burst of Wi-Fi jitter.
    /// Keep the standing queue watch and loss evidence for ordinary cuts.
    pub(super) fn withdraw_step(&mut self, now: Instant, fec: usize, period: Duration) {
        let from_kbps = self.encoder_kbps(fec, period);
        let reason = if self.measured_start_only() {
            self.current = self.pending[0].map_or(self.good, |step| step.before);
            self.next_probe = Some(now + self.fence_wait());
            "queue"
        } else {
            self.current = self.good;
            "verification_loss"
        };
        self.pending[0] = None;
        self.flat_rtt = None;
        self.reset_confirmation();
        let to_kbps = self.encoder_kbps(fec, period);
        self.failed_probes += 1;
        self.record(
            now,
            Change {
                kind: ChangeKind::ProbeFailed,
                reason,
                from_kbps,
                to_kbps,
                delivered_kbps: (self.delivered_bps / 1000) as u32,
                evidence: self.events.evidence(),
            },
        );
    }

    /// One keyframe cannot prove the path. Require video alone (including
    /// parity) above the measured rate in both halves of a full second.
    fn carried_above(&self, edge: u64, end: Instant) -> bool {
        let mut bits = [0u64; 2];
        for sent in &self.ring {
            let Some(age) = sent.at.and_then(|at| end.checked_duration_since(at)) else {
                continue;
            };
            if age < PROBE_EVERY * 2 {
                let packets = sent.packets.max(1);
                bits[usize::from(age >= PROBE_EVERY)] +=
                    u64::from(sent.bytes) * 8 * u64::from(packets.saturating_sub(sent.missing))
                        / u64::from(packets);
            }
        }
        bits.into_iter()
            .all(|n| n * 1000 > edge * PROBE_EVERY.as_millis() as u64)
    }

    /// Keep a single trial outstanding until feedback covers at least
    /// half a second at the applied rate. Ordinary Wi-Fi jitter and FEC
    /// repairs need not stop the climb, but they cannot prove the path
    /// can carry more than we measured.
    fn measured_trial(&mut self, now: Instant, ceiling: u64) -> Option<u64> {
        let fresh = self.ping_fresh(now) && !self.rtt.is_zero();
        let held = !fresh || self.host_limited(now) || self.has_loss();
        let elevated = self.rtt_elevated();
        let quiet = self.clean_for_verification(now)
            && self.queue_excess_now() <= super::signal::FLAT_MARGIN;
        let Some(step) = &mut self.pending[0] else {
            return (!held).then_some(NEAR_STEP_DIVISOR);
        };
        if held {
            step.clean_since = None;
            return None;
        }
        step.flat = quiet && (step.flat || step.clean_since.is_none());
        let since = *step.clean_since.get_or_insert(now);
        let end = self.last_ping?.checked_sub(self.rtt)?;
        let age = end.saturating_duration_since(since);
        if elevated || age < step.confirm {
            return None;
        }
        let Some(edge) = self.bad else {
            return Some(PROBE_STEP_DIVISOR);
        };
        let (flat, before) = (step.flat, step.before);
        let above = self.carried_above(edge, end);
        if above {
            // Even with ordinary jitter the previous step carried video.
            // A later failure need only go back that far. Keep the check
            // until the stricter confirmation below succeeds.
            self.good = self.good.max(before);
            if flat {
                return Some(PROBE_STEP_DIVISOR);
            }
        }
        // An underfilled picture (e.g. 60 fps in a 120 fps stream)
        // cannot confirm this step. Retain the rollback rate and only
        // try another small step. Beyond the wire allowance needed for
        // a full picture, wait longer. Keep the 60 s escape.
        let expired = self
            .near_bad
            .is_some_and(|at| now.saturating_duration_since(at) >= FORGET_BAD_AFTER);
        if !expired
            && (self.current >= ceiling
                || (!above && self.current * 100 > edge * 135 && age < CONFIRM_AFTER))
        {
            return None;
        }
        self.pending[0] = None;
        if expired {
            self.bad = None;
        }
        // Only a trial that carried the traffic can take a normal step.
        Some(if above {
            PROBE_STEP_DIVISOR
        } else {
            NEAR_STEP_DIVISOR
        })
    }

    /// No evidence this round: confirm earlier probe steps, then probe or
    /// return to `Full`.
    pub(super) fn advance(&mut self, now: Instant, probe_load: bool, fec: usize, period: Duration) {
        let measured = self.measured_start_only() && self.failed_at.is_none();
        // A pacing change hides in-flight loss. Require a new half-second
        // of visible feedback after that fence, even without an open step.
        let fenced = measured && self.fence.is_some_and(|f| now < f.at + PROBE_EVERY);
        if !probe_load || fenced || !self.events.uncovered_requests.is_empty() {
            self.reset_confirmation();
            return;
        }
        let ceiling = self.ceiling_total(fec, period);
        let near_step = if measured {
            let Some(divisor) = self.measured_trial(now, ceiling) else {
                return;
            };
            divisor
        } else {
            NEAR_STEP_DIVISOR
        };
        let host_limited = self.host_limited(now);
        let ping_fresh = self.ping_fresh(now);
        // On a path that has shown a queue, a step whose RTT has risen is
        // filling it, however slowly: it is not clean yet.
        let queued = !self.queue_peak.is_zero() && ping_fresh;
        let verifying = self.pending[0].is_some_and(|step| step.verify_floor.is_some());
        let verification_clean = !verifying || self.clean_for_verification(now);
        for slot in &mut self.pending {
            let Some(step) = slot else { continue };
            if !ping_fresh || !verification_clean || (step.retry && host_limited) {
                step.clean_since = None;
                continue;
            }
            if now.saturating_duration_since(*step.clean_since.get_or_insert(now)) < step.confirm
                || (queued && self.rtt > step.rtt + QUEUE_MARGIN)
            {
                continue;
            }
            if let Some(floor) = step.verify_floor {
                // A step without a measurable queue response validates the new
                // baseline. A lower RTT observed in the meantime still wins.
                self.minimum_rtt = self.rtt_floor.floor().map(|low| low.min(floor));
                self.excess_credit = 0;
                self.excess_high = 0;
            }
            if step.rate > self.good {
                // A failure now goes back to the rate before this step,
                // not to where the climb began.
                self.confirmed = Some(Confirmed {
                    before: self.good,
                    rate: step.rate,
                    at: now,
                    window: step.confirm.max(EVIDENCE_WINDOW),
                    retry: step.retry,
                });
            }
            self.good = self.good.max(step.rate);
            if step.retry {
                // The path carries more than the learned ceiling. Near the
                // rate that failed, it rises by this step and the next
                // retry may follow at once; well under it the edge has moved
                // (a dip that passed), and probes climb at the usual pace.
                if self.failed_at.is_some_and(|failed| {
                    step.rate * 100 >= failed * NEAR_BAD_PERCENT && step.rate <= failed
                }) {
                    self.learned = Some(step.rate);
                    self.next_retry = Some(now);
                } else {
                    self.learned = None;
                    self.next_retry = None;
                }
            }
            self.hold = HOLD;
            if self.bad.is_none_or(|bad| step.rate > bad) {
                self.bad = None;
                self.knee = HOLD;
                self.knee_until = None;
            }
            *slot = None;
        }
        self.pending.sort_by_key(|s| s.is_none());
        // A verification step goes alone.
        if verifying && self.pending[0].is_some() {
            return;
        }
        let verify_floor = self.verify_floor(now);
        if !ping_fresh || self.rtt.is_zero() || (self.rtt_elevated() && verify_floor.is_none()) {
            return;
        }
        // A PC that cannot send is the limit: no probe goes up until its
        // socket has been quiet for HOST_LOSS_HOLD.
        if host_limited {
            return;
        }
        let unconfirmed = self.pending.iter().any(Option::is_some);
        if self.current >= ceiling {
            let since = *self.at_ceiling.get_or_insert(now);
            if !unconfirmed && now.saturating_duration_since(since) >= FULL_AFTER {
                self.finish(now, fec, period);
            }
            return;
        }
        match (self.bad, self.near_bad) {
            (Some(bad), None) if self.current * 100 >= bad * 95 => self.near_bad = Some(now),
            (Some(bad), Some(since)) => {
                if self.current * 100 < bad * 95 {
                    self.near_bad = None;
                } else if now.saturating_duration_since(since) >= FORGET_BAD_AFTER && !unconfirmed {
                    self.bad = None;
                    self.near_bad = None;
                    self.forget_knee();
                    // A minute clean near it: the next failure there is new.
                    if self.learned.is_none() {
                        self.failed_at = None;
                        self.retry_wait = HOLD;
                    }
                }
            }
            _ => {}
        }
        if self.next_probe.is_some_and(|at| now < at) || self.pending[PENDING_CAP - 1].is_some() {
            return;
        }
        let mut divisor = if verify_floor.is_some() {
            NEAR_STEP_DIVISOR
        } else {
            PROBE_STEP_DIVISOR
        };
        let wait = PROBE_EVERY.max(self.fence_wait());
        if let Some(bad) = self.bad
            && (self.current + self.current / PROBE_STEP_DIVISOR) * 100 >= bad * NEAR_BAD_PERCENT
        {
            if unconfirmed {
                return;
            }
            divisor = near_step;
        }
        // The packet count per frame quantizes the encoder bitrate; a step that
        // changes nothing is no probe.
        let level = self.kbps_for(self.current, fec, period);
        // On a known knee, probes stop just under it until the wait is over.
        let limit = match (self.bad, self.knee_until) {
            (Some(bad), Some(until)) if now < until => {
                ceiling.min((bad * KNEE_CAP_PERCENT).div_ceil(100))
            }
            _ => ceiling,
        };
        // Up to the learned ceiling probes climb as before.
        let under = limit.min(self.learned.unwrap_or(u64::MAX));
        let step = (self.current / divisor).max(1);
        // The verification step goes alone and may not round up several
        // packet-size steps on a low-bitrate stream.
        let under = if verify_floor.is_some() {
            under.min(self.current + step)
        } else {
            under
        };
        let below = self.climb(self.current, step, under, ceiling, level, fec, period);
        let (next, retry) = match (below, self.learned) {
            (Some(next), _) => (next, false),
            (None, None) => return,
            // At the learned ceiling: hold until a retry is due, then one
            // small step past it, alone, to the next rate the encoder shows.
            (None, Some(learned)) => {
                if unconfirmed || self.next_retry.is_none_or(|at| now < at) {
                    return;
                }
                let from = learned.max(self.current);
                let step = (learned / NEAR_STEP_DIVISOR).max(1);
                match self.climb(from, step, limit, ceiling, level, fec, period) {
                    Some(next) => (next, true),
                    None => return,
                }
            }
        };
        let from_kbps = self.encoder_kbps(fec, period);
        let confirm = if measured {
            PROBE_EVERY
        } else {
            self.confirm_window(self.current, next)
        };
        let before = self.current;
        self.probe_from = Some(before);
        self.current = next;
        self.next_probe = Some(now + wait);
        if let Some(slot) = self.pending.iter_mut().find(|s| s.is_none()) {
            *slot = Some(Step {
                rate: next,
                before,
                clean_since: (!measured).then_some(now),
                flat: true,
                confirm,
                rtt: self.rtt,
                verify_floor,
                retry,
            });
        }
        self.probes += 1;
        self.raised_at = Some(now);
        if self.state == State::Floor {
            self.state = State::Limited;
        }
        let to_kbps = self.encoder_kbps(fec, period);
        self.record(
            now,
            Change {
                kind: ChangeKind::Probe,
                reason: "probe",
                from_kbps,
                to_kbps,
                delivered_kbps: (self.delivered_bps / 1000) as u32,
                evidence: Evidence::default(),
            },
        );
    }

    /// The first rate `step` apart above `from`, up to `limit`, at which the
    /// encoder runs faster than at `level`; `None` when there is none above
    /// the current rate. A step to the request itself always counts.
    #[allow(clippy::too_many_arguments)]
    fn climb(
        &self,
        from: u64,
        step: u64,
        limit: u64,
        ceiling: u64,
        level: u32,
        fec: usize,
        period: Duration,
    ) -> Option<u64> {
        let mut next = from;
        while next < limit && self.kbps_for(next, fec, period) <= level {
            next += step;
        }
        let next = next.min(limit);
        (next > self.current && (next >= ceiling || self.kbps_for(next, fec, period) > level))
            .then_some(next)
    }

    fn finish(&mut self, now: Instant, fec: usize, period: Duration) {
        let kbps = self.encoder_kbps(fec, period);
        self.cache = None;
        self.state = State::Full;
        self.reason = "healthy";
        self.bad = None;
        // The path carried the request: no ceiling, no edge and no queue
        // remembered. A later dip is a new edge, handled as the first was.
        self.learned = None;
        self.next_retry = None;
        self.retry_wait = HOLD;
        self.failed_at = None;
        self.queue_peak = Duration::ZERO;
        self.encoder_floor = None;
        self.encoder_floor_at = None;
        self.overshoots = 0;
        self.hold = HOLD;
        self.forget_knee();
        self.at_ceiling = None;
        self.near_bad = None;
        self.pending = [None; PENDING_CAP];
        self.confirmed = None;
        self.record(
            now,
            Change {
                kind: ChangeKind::Full,
                reason: "recovered",
                from_kbps: kbps,
                to_kbps: kbps,
                delivered_kbps: 0,
                evidence: Evidence::default(),
            },
        );
    }
}
