//! How a cable modem keeps its queue short: DOCSIS-PIE (RFC 8034, appendix A), which every DOCSIS
//! 3.1 modem has for uploads. Every 16 ms it works out from the queue's delay how likely it drops
//! a packet that comes in.

use super::Rng;

/// The delay it aims for, and how often it looks.
const TARGET_US: i64 = 10_000;
const EVERY_US: u64 = 16_000;
/// Nothing is dropped for this long after the first drop, nor before the queue is a third full
/// once it was quiet for [`QUIET_US`].
const BURST_US: u64 = 142_000;
const QUIET_US: u64 = 1_000_000;
const MEAN_BYTES: u64 = 1_024;
/// Chances are in billionths. They add up from packet to packet: below `LOW` none is dropped,
/// from `HIGH` on one certainly is.
const ONE: i64 = 1_000_000_000;
const LOW: i64 = ONE * 85 / 100;
const HIGH: i64 = LOW * 10;
/// The smaller the chance, the smaller its steps: below the first of each pair, this part of one.
const SLOWER: [(i64, i64); 6] = [
    (1_000, 2_048),
    (10_000, 512),
    (100_000, 128),
    (1_000_000, 32),
    (10_000_000, 8),
    (100_000_000, 2),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Inactive,
    Quiescent,
    Active,
}

pub(super) struct Pie {
    rng: Rng,
    state: State,
    chance: i64,
    summed: i64,
    delay_us: i64,
    burst_us: u64,
    quiet_us: u64,
    next_us: u64,
}

impl Pie {
    pub(super) fn new(seed: u64) -> Self {
        Pie {
            rng: Rng::new(seed),
            state: State::Inactive,
            chance: 0,
            summed: 0,
            delay_us: 0,
            burst_us: 0,
            quiet_us: 0,
            next_us: 0,
        }
    }

    /// The updates that are due by `now_us`; `queue_us` tells the queue's delay at a moment.
    pub(super) fn update(&mut self, now_us: u64, queue_us: impl Fn(u64) -> u64) {
        while self.next_us <= now_us {
            self.step(queue_us(self.next_us) as i64);
            self.next_us += EVERY_US;
        }
    }

    fn step(&mut self, delay_us: i64) {
        let before_us = std::mem::replace(&mut self.delay_us, delay_us);
        if self.burst_us > 0 {
            self.chance = 0;
            self.burst_us = self.burst_us.saturating_sub(EVERY_US);
        } else {
            // A quarter for each second above the target, 2.5 for each second it grew.
            let by = 250 * (delay_us - TARGET_US) + 2_500 * (delay_us - before_us);
            let by = match SLOWER.iter().find(|(below, _)| self.chance < *below) {
                Some((_, part)) => by / part,
                None if self.chance < ONE => (by * 2).min(ONE / 50),
                None if self.chance < 10 * ONE => (by * 8).min(ONE / 50),
                None => (by * 32).min(ONE / 50),
            };
            self.chance += by;
            if delay_us < 5_000 && before_us < 5_000 {
                self.chance = self.chance * 98 / 100;
            } else if delay_us > 200_000 {
                self.chance += ONE / 50;
            }
            self.chance = self.chance.clamp(0, LOW * 16);
        }
        let short = delay_us.max(before_us) < TARGET_US / 2;
        let quiet = short && self.chance == 0 && self.burst_us == 0;
        let counts = quiet && self.state == State::Quiescent;
        self.quiet_us = if counts { self.quiet_us + EVERY_US } else { 0 };
        match self.state {
            State::Active if quiet => self.state = State::Quiescent,
            State::Quiescent if self.quiet_us > QUIET_US => self.state = State::Inactive,
            _ => {}
        }
    }

    /// The queue was full and refused a packet, which counts as a drop.
    pub(super) fn full(&mut self) {
        self.summed = 0;
    }

    /// Whether a packet of `bytes` is dropped though there is room: `queued` bytes wait, of the
    /// `most` that may.
    pub(super) fn drops(&mut self, bytes: u64, queued: u64, most: u64) -> bool {
        if self.burst_us > 0 {
            return false;
        }
        if self.chance == 0 {
            self.summed = 0;
        }
        if self.state == State::Inactive {
            if queued < most / 3 {
                return false;
            }
            self.state = State::Quiescent;
        }
        let chance = (self.chance * bytes as i64 / MEAN_BYTES as i64).min(LOW);
        self.summed += chance;
        let short = self.delay_us < TARGET_US / 2 && self.chance < ONE / 5;
        if short || queued <= 2 * MEAN_BYTES || self.summed < LOW {
            return false;
        }
        if self.summed < HIGH && self.rng.below(ONE as u64) as i64 > chance {
            return false;
        }
        self.summed = 0;
        if self.state == State::Quiescent {
            (self.state, self.burst_us) = (State::Active, BURST_US);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::link::LinkCfg;
    use super::super::{percentile, scenarios, simulate};

    /// An upload alone on 35 Mbps, with 250 ms of buffer: the queue's median and 95th percentile.
    fn queue_ms(short_queue: bool) -> [u64; 2] {
        let mut sc = scenarios::lan_1g();
        sc.stream.count = 0;
        sc.link = LinkCfg {
            capacity: vec![(0, 35_000)],
            buffer_ms: 250,
            base_delay_ms: 10,
            downloads: 1,
            short_queue,
            ..LinkCfg::default()
        };
        let mut queue = simulate(&sc, 1).queue.split_off(100);
        queue.sort_unstable();
        [50, 95].map(|percent| percentile(&queue, percent) / 1_000)
    }

    /// Comcast's modems (arXiv 2107.13968) took about 250 ms in all without it, and 15 to 30 with.
    #[test]
    fn it_keeps_the_queue_of_an_upload_short() {
        let ([_, long], [half, short]) = (queue_ms(false), queue_ms(true));
        assert!((230..=250).contains(&long), "{long}");
        assert!((7..=12).contains(&half) && short <= 20, "{half} {short}");
    }
}
