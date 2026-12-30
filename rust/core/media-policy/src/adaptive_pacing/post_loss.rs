//! Post-loss wired pacing policy scoped strictly to `AdaptivePacing::new_after_loss`.

/// Policy knobs for post-loss wired handoff (used to compare candidates in `path_sim`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PostLossConfig {
    /// Optional fraction `(num, den)` of `failed_bps` capping the post-loss ceiling.
    pub(super) failed_cap: Option<(u64, u64)>,
    /// Lock `learned_ceiling = Some(probe.stable)` when a probe drops packets.
    pub(super) lock_on_probe_loss: bool,
    /// Also lock `learned_ceiling` when non-probe `PacketLoss` cuts the rate.
    pub(super) lock_on_packet_loss: bool,
    /// Cut fraction `(num, den)` on non-probe `PacketLoss`.
    pub(super) packet_loss_cut: (u64, u64),
    /// Treat a single unrecoverable keyframe as substantial loss.
    pub(super) single_keyframe_cut: bool,
    /// Minimum FEC percentage required to probe upward (`0` allows probing at any FEC).
    pub(super) min_probe_fec_percent: usize,
}

impl PostLossConfig {
    /// Bare #40 baseline: no ceiling cap, no learned ceiling lock, standard 2-frame /2 cuts.
    #[cfg(test)]
    pub(super) const BARE_40: Self = Self {
        failed_cap: None,
        lock_on_probe_loss: false,
        lock_on_packet_loss: false,
        packet_loss_cut: (1, 2),
        single_keyframe_cut: false,
        min_probe_fec_percent: 0,
    };

    /// Candidate 2 (`failed_bps / 2` cap, `ProbeLoss` lock, `old * 3 / 4` cut, 1-keyframe cut).
    #[cfg(test)]
    pub(super) const CAND_2_HALF: Self = Self {
        failed_cap: Some((1, 2)),
        lock_on_probe_loss: true,
        lock_on_packet_loss: false,
        packet_loss_cut: (3, 4),
        single_keyframe_cut: true,
        min_probe_fec_percent: 0,
    };

    /// Candidate 2 variant (`failed_bps * 3 / 4` cap).
    #[cfg(test)]
    pub(super) const CAND_2_THREE_QUARTERS: Self = Self {
        failed_cap: Some((3, 4)),
        lock_on_probe_loss: true,
        lock_on_packet_loss: false,
        packet_loss_cut: (3, 4),
        single_keyframe_cut: true,
        min_probe_fec_percent: 0,
    };

    /// Candidate 2 variant that also locks `learned_ceiling` on `PacketLoss`.
    #[cfg(test)]
    pub(super) const CAND_2_HALF_LOCK_PKT: Self = Self {
        failed_cap: Some((1, 2)),
        lock_on_probe_loss: true,
        lock_on_packet_loss: true,
        packet_loss_cut: (3, 4),
        single_keyframe_cut: true,
        min_probe_fec_percent: 0,
    };

    /// Candidate 2 variant with standard `/ 2` PacketLoss cut + ProbeLoss lock.
    #[cfg(test)]
    pub(super) const CAND_2_PKT_HALF: Self = Self {
        failed_cap: Some((1, 2)),
        lock_on_probe_loss: true,
        lock_on_packet_loss: false,
        packet_loss_cut: (1, 2),
        single_keyframe_cut: true,
        min_probe_fec_percent: 0,
    };

    /// Candidate 3 variant with `/ 2` PacketLoss cut, lock on PacketLoss/ProbeLoss, and low-FEC guard.
    #[cfg(test)]
    pub(super) const CAND_3_PKT_HALF_LOCK: Self = Self {
        failed_cap: Some((1, 2)),
        lock_on_probe_loss: true,
        lock_on_packet_loss: true,
        packet_loss_cut: (1, 2),
        single_keyframe_cut: true,
        min_probe_fec_percent: 10,
    };

    /// Candidate 3 (`failed_bps / 2` + `fec_percent < 10` probe guard) without `PacketLoss` `/2` cut.
    #[cfg(test)]
    pub(super) const CAND_3_3Q_GUARD: Self = Self {
        failed_cap: Some((1, 2)),
        lock_on_probe_loss: true,
        lock_on_packet_loss: false,
        packet_loss_cut: (3, 4),
        single_keyframe_cut: true,
        min_probe_fec_percent: 10,
    };

    /// Candidate 3 (`failed_bps * 3/4`, `ProbeLoss` lock, `/2` PacketLoss cut, 1-kf cut, `fec >= 10`).
    #[cfg(test)]
    pub(super) const CAND_3_3Q_PKT_HALF: Self = Self {
        failed_cap: Some((3, 4)),
        lock_on_probe_loss: true,
        lock_on_packet_loss: false,
        packet_loss_cut: (1, 2),
        single_keyframe_cut: true,
        min_probe_fec_percent: 10,
    };

    /// Proven safest post-loss wired pacing policy: `failed_bps / 2` ceiling cap,
    /// `ProbeLoss` learned ceiling lock, `/2` PacketLoss cut, single-keyframe cut,
    /// and `fec_percent >= 10` probe guard.
    pub(super) const DEFAULT: Self = Self {
        failed_cap: Some((1, 2)),
        lock_on_probe_loss: true,
        lock_on_packet_loss: false,
        packet_loss_cut: (1, 2),
        single_keyframe_cut: true,
        min_probe_fec_percent: 10,
    };
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PostLoss {
    pub(super) config: PostLossConfig,
    pub(super) inherited: bool,
    pub(super) failed_bps: Option<u64>,
    learned_ceiling: Option<u64>,
    /// A single repair on a recovery step earns the first, shorter wait.
    /// Startup probes can already lose packets at the port's hard limit.
    retry_repair: bool,
    retries: u8,
    /// Rate proven before a long recheck, until the next quiet interval ends.
    released: Option<(u64, std::time::Instant)>,
    /// A single outage says nothing about port speed. Even repeated losses
    /// after a probe can lower its limit by only two eighth-steps.
    last_failure: Option<std::time::Instant>,
    retreats: u8,
    fec_percent: usize,
    keyframe_failed: bool,
}

impl PostLoss {
    pub(super) fn new(failed_bps: Option<u64>, config: PostLossConfig) -> Self {
        Self {
            config,
            inherited: false,
            failed_bps: failed_bps.filter(|&bps| bps > 0),
            learned_ceiling: None,
            retry_repair: false,
            retries: 0,
            released: None,
            last_failure: None,
            retreats: 0,
            fec_percent: 20,
            keyframe_failed: false,
        }
    }

    pub(super) fn set_fec_percent(&mut self, fec_percent: usize) {
        self.fec_percent = fec_percent;
    }

    pub(super) fn ceiling(&self, route_ceiling: u64, needed: u64, encoder_kbps: u32) -> u64 {
        let min_floor = needed.saturating_add(needed / 4).max(1_000_000);
        let seed_floor = u64::from(encoder_kbps).saturating_mul(2000).max(min_floor);
        let mut cap = route_ceiling.max(1);
        if let (Some(failed), Some((num, den))) = (self.failed_bps, self.config.failed_cap) {
            let bounded = (failed.saturating_mul(num) / den).max(seed_floor);
            cap = cap.min(bounded);
        }
        if let Some(learned) = self.learned_ceiling {
            cap = cap.min(learned.max(min_floor));
        }
        cap.max(1)
    }

    pub(super) fn cap_ceiling(&self, ceiling: u64, floor: u64) -> u64 {
        self.learned_ceiling
            .map_or(ceiling, |learned| ceiling.min(learned.max(floor)))
            .max(1)
    }

    pub(super) fn on_failed_block(&mut self, keyframe: bool) {
        if keyframe && self.config.single_keyframe_cut {
            self.keyframe_failed = true;
        }
    }

    pub(super) fn clear_keyframe_failed(&mut self) {
        self.keyframe_failed = false;
    }

    pub(super) fn take_keyframe_failed(&mut self) -> bool {
        std::mem::take(&mut self.keyframe_failed)
    }

    pub(super) fn on_probe_loss(&mut self, stable: u64, single_repair: bool) {
        if self.config.lock_on_probe_loss {
            self.retry_repair =
                single_repair && self.retries == 0 && self.learned_ceiling.is_none();
            let stable = self
                .released
                .take()
                .map_or(stable, |(cap, _)| stable.min(cap));
            self.learned_ceiling = Some(self.learned_ceiling.map_or(stable, |c| c.min(stable)));
        }
    }

    fn retry_interval(&self) -> std::time::Duration {
        let minutes = match self.retries {
            0 if self.retry_repair => 1,
            0 => 5,
            1 => 15,
            2 => 30,
            _ => 60,
        };
        std::time::Duration::from_secs(minutes * 60)
    }

    /// The next frame recomputes the original route and failed-rate bounds.
    /// A step can pass on small pictures without proving a higher port speed.
    pub(super) fn retry_after_clean(
        &mut self,
        current: u64,
        now: std::time::Instant,
        clean: std::time::Duration,
    ) {
        if self.at_learned_limit(current) && clean >= self.retry_interval() {
            self.learned_ceiling = None;
            self.retries = self.retries.saturating_add(1);
            self.retry_repair = false;
            self.released = Some((current, now + self.retry_interval()));
        }
    }

    /// The wire floor may have risen above the learned limit.
    pub(super) fn at_learned_limit(&self, current: u64) -> bool {
        self.learned_ceiling().is_some_and(|limit| current >= limit)
    }

    pub(super) fn limit_failed(
        &mut self,
        now: std::time::Instant,
        current: u64,
        loss: bool,
        failed_picture: bool,
    ) -> bool {
        // A tiny picture can pass a probe that the next scene change
        // overflows. Two failures within a minute warrant a smaller limit.
        // Two 7/8 steps keep at least 49/64 of the original learned pace.
        if failed_picture && self.learned_ceiling == Some(current) && self.retreats < 2 {
            let recent = self.last_failure.replace(now).is_some_and(|at| {
                now.saturating_duration_since(at) <= std::time::Duration::from_secs(60)
            });
            if recent {
                self.retreats += 1;
                self.learned_ceiling = Some(current - current / 8);
                return true;
            }
        }
        let Some((limit, until)) = self.released else {
            return false;
        };
        if now >= until {
            self.released = None;
            self.retreats = 0;
            self.last_failure = None;
        } else if loss && current > limit {
            self.learned_ceiling = Some(limit);
            self.released = None;
            return true;
        }
        false
    }

    pub(super) fn packet_loss_rate(&mut self, old: u64, floor: u64, ceiling: u64) -> u64 {
        self.retry_repair = false;
        let (num, den) = self.config.packet_loss_cut;
        let next = (old.saturating_mul(num) / den).clamp(floor, self.cap_ceiling(ceiling, floor));
        if self.config.lock_on_packet_loss {
            self.learned_ceiling = Some(self.learned_ceiling.map_or(next, |c| c.min(next)));
        }
        next
    }

    pub(super) fn probe_allowed(&self) -> bool {
        self.fec_percent >= self.config.min_probe_fec_percent
    }

    pub(super) fn learned_ceiling(&self) -> Option<u64> {
        self.learned_ceiling
    }
}
