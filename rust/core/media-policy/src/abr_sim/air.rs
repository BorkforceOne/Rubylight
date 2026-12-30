//! Taking turns on a Wi-Fi channel, by the rule of the standard (802.11 DCF): every device that
//! has something to send counts down a random number of slots while the channel is free, and the
//! first to reach zero sends. The others keep what they have left. Two that reach zero together
//! spoil each other's turn and draw from twice the range next time.
//!
//! The numbers are the standard's, for a best-effort queue of an access point. With one neighbour
//! that always sends, ns-3 gives the same waits (3.44, 802.11ax). With three it gives shorter
//! ones, because there about half of the turns that meet still get through: the longest waits here
//! are up to 1.6 times as long. Devices that upload may draw from wider ranges than an access
//! point; with them neither the shares nor the longest waits change much.

use super::Rng;

/// The wait before the count, one slot, and the ranges it is drawn from.
const PAUSE_US: u64 = 43;
const SLOT_US: u64 = 9;
const RANGE: u64 = 15;
const RANGE_MAX: u64 = 63;
/// Before the first packet of a turn, and after the last: preamble, gap and answer, rounded.
const BEFORE_US: u64 = 50;
const AFTER_US: u64 = 60;
/// One turn: this many packets at most, and this long.
const TURN_PACKETS: u64 = 256;
const TURN_US: u64 = 5_484;

pub(super) struct Air {
    rng: Rng,
    /// What each device has left to count and the range it was drawn from. The first is ours; the
    /// others always have something to send.
    devices: Vec<(u64, u64)>,
    /// The channel is free from here on.
    free_us: u64,
    /// Our last turn: when it began, when its last packet is through, and its packets.
    began_us: u64,
    through_us: u64,
    packets: u64,
}

impl Air {
    pub(super) fn new(neighbours: usize, seed: u64) -> Self {
        let mut rng = Rng::new(seed);
        let devices = (0..=neighbours)
            .map(|_| (rng.below(RANGE + 1), RANGE))
            .collect();
        Air {
            rng,
            devices,
            free_us: 0,
            began_us: 0,
            through_us: 0,
            packets: TURN_PACKETS,
        }
    }

    /// When a packet that came at `came_us` and takes `takes_us` can start, no sooner than
    /// `from_us`. It joins our turn if it was waiting when that began.
    pub(super) fn start_us(&mut self, came_us: u64, from_us: u64, takes_us: u64) -> u64 {
        let joins = came_us <= self.began_us
            && from_us <= self.through_us
            && self.packets < TURN_PACKETS
            && self.through_us + takes_us <= self.began_us + TURN_US;
        if joins {
            return self.through_us;
        }
        let turn_us = (TURN_PACKETS * takes_us).min(TURN_US);
        if self.devices.len() == 1 {
            self.free_us = self.free_us.max(from_us);
        }
        while self.free_us < from_us {
            self.next_turn(false, turn_us);
        }
        while !self.next_turn(true, turn_us) {}
        self.began_us = self.free_us;
        self.through_us = self.free_us + BEFORE_US;
        self.packets = 0;
        self.through_us
    }

    /// The packet took its place and is through at `us`.
    pub(super) fn sent(&mut self, us: u64) {
        (self.through_us, self.free_us) = (us, us + AFTER_US);
        self.packets += 1;
    }

    /// Lets the next device send, us among them if we want to: true when it is our turn.
    fn next_turn(&mut self, we_want: bool, turn_us: u64) -> bool {
        let first = usize::from(!we_want);
        let wait = self.devices[first..].iter().map(|d| d.0).min().unwrap_or(0);
        self.free_us += PAUSE_US + SLOT_US * wait;
        let (mut senders, mut ours) = (0, false);
        for (n, device) in self.devices.iter_mut().enumerate().skip(first) {
            device.0 -= wait;
            if device.0 == 0 {
                senders += 1;
                ours |= n == 0;
            }
        }
        for device in self.devices[first..].iter_mut().filter(|d| d.0 == 0) {
            device.1 = if senders == 1 {
                RANGE
            } else {
                (2 * device.1 + 1).min(RANGE_MAX)
            };
            device.0 = self.rng.below(device.1 + 1);
        }
        if senders == 1 && ours {
            return true;
        }
        self.free_us += BEFORE_US + turn_us + AFTER_US;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A queue that never empties, 10 µs a packet: the share of the packets the channel would
    /// carry for us alone, and the longest wait between two of ours.
    fn full_queue(neighbours: usize) -> (u64, u64) {
        let mut air = Air::new(neighbours, 7);
        let (mut at, mut longest) = (0, 0);
        for _ in 0..200_000 {
            let start = air.start_us(0, at, 10);
            longest = longest.max(start - at);
            at = start + 10;
            air.sent(at);
        }
        (2_000_000 * 100 / at, longest)
    }

    #[test]
    fn devices_with_full_queues_get_equal_shares() {
        assert!((90..=94).contains(&full_queue(0).0), "{:?}", full_queue(0));
        assert!((43..=47).contains(&full_queue(1).0), "{:?}", full_queue(1));
        let (share, longest) = full_queue(3);
        assert!((16..=21).contains(&share), "{share}");
        assert!((20_000..150_000).contains(&longest), "{longest}");
    }

    #[test]
    fn a_packet_joins_only_a_turn_it_was_waiting_for() {
        let mut air = Air::new(0, 1);
        let first = air.start_us(0, 0, 10);
        air.sent(first + 10);
        assert_eq!(air.start_us(0, first + 10, 10), first + 10);
        air.sent(first + 20);
        let late = air.start_us(first + 5, first + 20, 10);
        assert!(late >= first + 20 + AFTER_US + PAUSE_US + BEFORE_US);
    }
}
