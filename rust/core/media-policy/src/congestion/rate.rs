//! AIMD delay-based rate control, loss-based rate limits, recovery tracking, and pacing.

use std::time::Duration;

use super::{
    ADDITIVE_INCREASE, APP_LIMITED, BaseDelay, Change, ChangeKind, Congestion, DECREASE_FACTOR,
    Decision, ENCODER_SHARE, FEC_ABSORBS, FORGET_CAPACITY, GROWTH_SLACK_BYTES, LOSS_CUT_GAP_US,
    LOSS_HELD_US, LOSS_HIGH, LOSS_LOW, MAX_CUT, MIN_ADDITIVE_BPS, MIN_SOURCE_SHARE,
    MULTIPLICATIVE_INCREASE, NEAR_CAPACITY, OVERUSE_PENDING_US, PACE_FRACTION, PACE_HEADROOM,
    PACE_PROBE_FACTOR, PACE_PROBE_US, PACE_SAMPLES, PACE_WINDOW_US, RECOVERED_FRACTION, RECOVERIES,
    RECOVERY_CAP_US, RateState, STALE_US, Trendline,
};

impl Congestion {
    /// Run the rate control: `fec_percent` is the parity share in use (parity per 100 data
    /// packets), `source` the share of the stream's frames the source sends while they are full
    /// (`LinkControl::source_share`), `None` for a picture that needs little.
    pub fn tick(
        &mut self,
        now_us: u64,
        rtt: Duration,
        fec_percent: u32,
        source: Option<f64>,
    ) -> Decision {
        self.fec_percent = fec_percent;
        self.source = source.map(|share| share.clamp(MIN_SOURCE_SHARE, 1.));
        if self.source.is_some() {
            self.held_loss = None;
        }
        let dt = self
            .last_tick
            .replace(now_us)
            .map_or(0., |last| now_us.saturating_sub(last) as f64 / 1e6)
            .min(1.);
        let stale = self
            .last_feedback
            .is_none_or(|at| now_us.saturating_sub(at) >= STALE_US);
        if stale {
            if self.limited {
                self.note(ChangeKind::Stale, self.target_bps(), self.max_bps, 0, 0.);
                self.limited = false;
            }
            self.delay_bps = self.max_bps as f64;
            self.loss_bps = self.max_bps as f64;
            self.state = RateState::Hold;
            self.overuse_since = None;
            self.held_loss = None;
            self.inter.reset();
            self.trend = Trendline::default();
            self.acked.clear();
            self.acked_received_sum = 0;
            self.acked_sent_sum = 0;
            self.sent_unacked = 0;
            self.losses.clear();
            self.losses_packets_sum = 0;
            self.losses_lost_sum = 0;
            self.last_arrival = None;
            self.base_delay = BaseDelay::default();
            self.capacity_bps = None;
            self.recovering = None;
            self.loss_fence_us = None;
            self.bottleneck.clear();
            self.bottleneck_bps = None;
            self.last_bottleneck_us = None;
            self.bottleneck_active = false;
            return super::Decision::default();
        }
        if self.bottleneck_active
            && self
                .last_bottleneck_us
                .is_none_or(|at| now_us.saturating_sub(at) > PACE_WINDOW_US + PACE_PROBE_US)
        {
            self.bottleneck.clear();
            self.bottleneck_bps = None;
            self.last_bottleneck_us = None;
            self.bottleneck_active = false;
        }
        let before = self.target_bps();
        let acked = self.acked_bps();
        let rtt_us = rtt.as_micros().min(u128::from(u64::MAX)) as u64;
        self.delay_rate(now_us, dt, acked, rtt_us);
        self.loss_rate(now_us, dt, before, rtt_us);
        let target = self.target_bps();
        self.track_recovery(now_us, before, target);
        if target >= self.max_bps && self.limited {
            self.limited = false;
            self.note(ChangeKind::Restored, before, target, acked.unwrap_or(0), 0.);
        } else if target < self.max_bps {
            self.limited = true;
        }
        super::Decision {
            video_bps: (target < self.max_bps).then_some(target),
            pace_bps: self.pace_bps(now_us),
        }
    }

    fn delay_rate(&mut self, now_us: u64, dt: f64, acked: Option<u64>, rtt_us: u64) {
        if self.state == RateState::Decrease {
            self.overuse_since.get_or_insert(now_us);
        }
        if let Some(since) = self.overuse_since {
            if self.queue_stands() {
                self.overuse_since = None;
                self.state = RateState::Decrease;
            } else {
                // Neither a cut nor a sample of the link's capacity.
                if now_us.saturating_sub(since) >= OVERUSE_PENDING_US {
                    self.overuse_since = None;
                    self.counters.overuse_held += 1;
                }
                if self.state == RateState::Decrease {
                    self.state = RateState::Hold;
                }
            }
        }
        match self.state {
            RateState::Hold => {}
            RateState::Increase => {
                let limit = if self.source.is_some() {
                    self.applied.back().map(|&(_, bps)| {
                        let slack = (GROWTH_SLACK_BYTES * 8_000_000)
                            .checked_div(self.frame_us)
                            .unwrap_or(0);
                        (APP_LIMITED * bps as f64).max((bps + slack) as f64)
                    })
                } else {
                    acked.map(|a| APP_LIMITED * a as f64 + 10_000.)
                };
                if limit.is_some_and(|limit| self.delay_bps >= limit) {
                    return;
                }
                let near = self
                    .capacity_bps
                    .zip(self.sent_bps())
                    .is_some_and(|(cap, sent)| sent as f64 >= NEAR_CAPACITY * cap);
                let grown = if near {
                    self.delay_bps + (ADDITIVE_INCREASE * self.delay_bps).max(MIN_ADDITIVE_BPS) * dt
                } else {
                    self.delay_bps * (1. + MULTIPLICATIVE_INCREASE).powf(dt)
                };
                let grown = limit.map_or(grown, |limit| grown.min(limit.max(self.delay_bps)));
                self.delay_bps = grown.min(self.max_bps as f64);
                // The link carries more than it did: forget the old capacity.
                if let (Some(cap), Some(a)) = (self.capacity_bps, acked)
                    && a as f64 > FORGET_CAPACITY * cap
                {
                    self.capacity_bps = None;
                }
            }
            RateState::Decrease => {
                let due = self
                    .last_decrease
                    .is_none_or(|at| now_us.saturating_sub(at) >= rtt_us);
                if let (true, Some(acked)) = (due, acked) {
                    let from = self.target_bps();
                    // A source that sends this share of its bitrate needs that much more of it.
                    let share = self.source_share().unwrap_or(1.);
                    let aimed = DECREASE_FACTOR * acked as f64 / share;
                    if aimed < self.delay_bps {
                        // Something else may hold the encoder far below this target: the most one
                        // cut takes is counted from what runs, or cuts would change nothing.
                        let running = self.applied.back().map_or(self.delay_bps, |&(_, bps)| {
                            self.delay_bps.min(bps as f64 / ENCODER_SHARE)
                        });
                        self.delay_bps = aimed.max(running * (1. - MAX_CUT));
                        self.delay_bps = self.delay_bps.max(self.min_bps as f64);
                        self.counters.overuse_cuts += 1;
                        self.last_decrease = Some(now_us);
                        self.note(ChangeKind::Overuse, from, self.target_bps(), acked, 0.);
                    }
                    self.capacity_bps = Some(match self.capacity_bps {
                        Some(cap) => 0.95 * cap + 0.05 * acked as f64,
                        None => acked as f64,
                    });
                }
                self.state = RateState::Hold;
            }
        }
    }

    /// The share of packets lost that FEC no longer carries.
    fn loss_threshold(&self) -> f64 {
        let parity = f64::from(self.fec_percent) / (100. + f64::from(self.fec_percent));
        LOSS_HIGH.max(FEC_ABSORBS * parity)
    }

    /// Loss below this share lets `loss_bps` recover: at least [`LOSS_LOW`],
    /// and up to half of [`Self::loss_threshold`] so FEC-repaired background
    /// loss does not permanently trap the bitrate after a burst.
    fn loss_recovery_threshold(&self) -> f64 {
        LOSS_LOW.max(0.5 * self.loss_threshold())
    }

    fn loss_rate(&mut self, now_us: u64, dt: f64, before: u64, rtt_us: u64) {
        let max_bps = self.max_bps as f64;
        let Some(loss) = self.loss() else {
            if self.losses_packets_sum > 0 && self.losses_lost_sum == 0 && self.loss_bps < max_bps {
                self.loss_bps =
                    (self.loss_bps * (1. + MULTIPLICATIVE_INCREASE).powf(dt)).min(max_bps);
            }
            return;
        };
        if loss > self.loss_threshold() {
            let due = self
                .last_loss_cut
                .is_none_or(|at| now_us.saturating_sub(at) >= LOSS_CUT_GAP_US + rtt_us);
            if due {
                let sent = self.sent_bps();
                // Cuts held back lately count as made, unless the picture got busy since.
                let from = self
                    .held_loss
                    .filter(|&(at, level)| {
                        now_us.saturating_sub(at) < LOSS_HELD_US
                            && sent.is_some_and(|sent| sent as f64 <= level)
                    })
                    .map_or(before as f64, |(at, level)| {
                        let since = now_us.saturating_sub(at) as f64 / 1e6;
                        (level * (1. + MULTIPLICATIVE_INCREASE).powf(since)).min(before as f64)
                    });
                let cut = (from * (1. - 0.5 * loss)).max(self.min_bps as f64);
                // A light picture sends less than the cut would allow: the loss is not the
                // rate's doing, and the rate could not grow back while so little is sent.
                let lowers = self.source.is_some()
                    || self.queue_stands()
                    || sent.is_none_or(|sent| cut < sent as f64);
                self.last_loss_cut = Some(now_us);
                self.loss_fence_us = Some(now_us.saturating_add(rtt_us));
                self.losses.clear();
                self.losses_packets_sum = 0;
                self.losses_lost_sum = 0;
                if lowers {
                    self.held_loss = None;
                    self.loss_bps = cut;
                    // The delay-based rate starts its climb from here too.
                    self.delay_bps = self.delay_bps.min(cut);
                    self.counters.loss_cuts += 1;
                    self.note(ChangeKind::Loss, before, self.target_bps(), 0, loss);
                } else {
                    self.held_loss = Some((now_us, cut));
                    self.counters.loss_held += 1;
                }
            }
        } else if loss < self.loss_recovery_threshold() && self.loss_bps < max_bps {
            self.loss_bps = (self.loss_bps * (1. + MULTIPLICATIVE_INCREASE).powf(dt)).min(max_bps);
        }
    }

    fn track_recovery(&mut self, now_us: u64, before: u64, target: u64) {
        if target < before && self.recovering.is_none() {
            self.recovering = Some((now_us, before as f64));
        }
        if let Some((since, from)) = self.recovering {
            let elapsed = now_us.saturating_sub(since);
            if target as f64 >= RECOVERED_FRACTION * from || elapsed >= RECOVERY_CAP_US {
                self.recovering = None;
                if self.recoveries.len() == RECOVERIES {
                    self.recoveries.pop_front();
                }
                self.recoveries.push_back(elapsed.min(RECOVERY_CAP_US));
            }
        }
    }

    /// The pace to apply, bps: none while the link carries the whole request.
    pub(super) fn pace_bps(&self, now_us: u64) -> Option<u64> {
        if self.target_bps() >= self.max_bps {
            return None;
        }
        let est = self.bottleneck_bps?;
        let target_floor = self.target_bps() as f64 * PACE_HEADROOM;
        let recent = self
            .bottleneck
            .iter()
            .filter(|(at, _)| at.saturating_add(PACE_WINDOW_US) >= now_us)
            .count();
        if recent >= PACE_SAMPLES {
            return Some((est * PACE_FRACTION).max(target_floor) as u64);
        }
        if self.bottleneck_active
            && self
                .last_bottleneck_us
                .is_some_and(|at| now_us.saturating_sub(at) <= PACE_WINDOW_US + PACE_PROBE_US)
        {
            return Some((est * PACE_PROBE_FACTOR).max(target_floor) as u64);
        }
        None
    }

    fn note(&mut self, kind: ChangeKind, from_bps: u64, to_bps: u64, acked_bps: u64, loss: f64) {
        self.change = Some(Change {
            kind,
            from_bps,
            to_bps,
            acked_bps,
            loss,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::congestion::{Feedback, PacketResult};

    #[test]
    fn stale_resets_windowed_state_while_preserving_cumulative_metrics() {
        let mut cc = Congestion::new(2_000_000, 50_000_000);
        let rtt = Duration::from_millis(10);
        let packets: Vec<PacketResult> = (0..120)
            .map(|i| PacketResult {
                sent_us: i * 1_000,
                arrival_us: (i % 20 != 0).then_some(i * 1_200 + 5_000),
                wire_bytes: 1_200,
            })
            .collect();
        cc.on_feedback(
            120_000,
            Feedback {
                packets: &packets,
                stride: 1,
                late: 1,
                skipped: 2,
            },
            64,
        );
        cc.capacity_bps = Some(20_000_000.);
        cc.sent_unacked = 4_800;
        let _ = cc.tick(120_000, rtt, 0, None);
        let counters_before = cc.counters();
        let delay_before = cc.stream_delay().count();
        assert!(counters_before.reports > 0);
        assert!(delay_before > 0);
        assert!(!cc.acked.is_empty());
        assert!(!cc.losses.is_empty());

        let stale_at = 120_000 + STALE_US;
        let decision = cc.tick(stale_at, rtt, 0, None);
        assert_eq!(decision, Decision::default());
        assert!(cc.acked.is_empty());
        assert_eq!(cc.acked_received_sum, 0);
        assert_eq!(cc.acked_sent_sum, 0);
        assert_eq!(cc.sent_unacked, 0);
        assert!(cc.losses.is_empty());
        assert_eq!(cc.losses_packets_sum, 0);
        assert_eq!(cc.losses_lost_sum, 0);
        assert_eq!(cc.last_arrival, None);
        assert_eq!(cc.capacity_bps, None);
        assert_eq!(cc.usage(), crate::congestion::Usage::Normal);
        assert_eq!(cc.target_bps(), 50_000_000);
        // Cumulative diagnostics remain intact across roam/drop reset.
        assert_eq!(cc.counters().reports, counters_before.reports);
        assert_eq!(cc.counters().packets, counters_before.packets);
        assert_eq!(cc.stream_delay().count(), delay_before);
    }
}
