//! Parity for a burst of loss, paid for by the picture instead of the link.
//!
//! Losses come in bursts. In one player's 3.6 hours on Wi-Fi, 309 of them took four pictures in
//! the median and one packet in five, so the picture that repairs a loss is lost to the same
//! burst, and so is the one after it. The first picture a client reports lost therefore raises
//! the parity to what the reported density needs ([`percent_for`]) until [`HOLD`] after the last
//! loss of that kind. Any Moonlight client reads the new share from the packets themselves.
//!
//! A link that is only too full must not get worse by it, so the raise keeps what goes over the
//! link about the same and hides little from the bitrate controllers:
//!
//! - The encoder gives up what the parity takes ([`encoder_kbps`]).
//! - Until its pictures have shrunk, and where they do not, a picture carries only the parity
//!   that fits the size recent pictures had on the wire ([`picture_percent`], [`Average`]). A
//!   repair may use [`REPAIR_PICTURES`] of them. Pictures of uneven size are filled up to that
//!   average, so a stream whose encoder has nothing to give up can send somewhat more.
//! - A block that only the raise saved usually counts as lost with the controllers
//!   ([`needed_raise`]). One that lost only its end to a full queue shows no hole and does not.
//!   The stream's ordinary share, which pacing and the controllers budget with, stays.

use std::time::{Duration, Instant};

use rubylight_wire::fec_status::Status;

use crate::packet::conventional_fec;
use crate::pyrowave::fec_parameters;

/// How long a raise outlasts the last loss that ordinary parity could not repair.
pub const HOLD: Duration = Duration::from_millis(600);
/// The most parity a conventional codec's stream carries, in percent of its data.
pub const MAX_PERCENT: usize = 80;
/// Average pictures a repair picture may use on the wire, which is the least its size limit
/// leaves it without a raise ([`crate::network_pacing::two_frames`]).
pub const REPAIR_PICTURES: usize = 2;

/// The share of its packets a block lost that could not be rebuilt: the holes among those up to
/// the last one that came, and at least its parity, which was not enough. What would come after
/// the last one counts for nothing, since a report can go out before it is due.
pub fn lost_share(status: &Status) -> f32 {
    let sent = u32::from(status.data) + u32::from(status.parity);
    holes(status).max(f32::from(status.parity) / sent.max(1) as f32)
}

/// The share of missing packets among those up to the last one that came.
fn holes(status: &Status) -> f32 {
    let missing = u32::from(status.missing_before_highest);
    let seen = u32::from(status.received_data) + u32::from(status.received_parity) + missing;
    missing as f32 / seen.max(1) as f32
}

/// Whether a rebuilt block had more holes than parity of `ordinary` percent fills. `reordered`
/// is the share of packets this path delivers late anyway, which are no loss.
pub fn needed_raise(status: &Status, ordinary: usize, reordered: f32) -> bool {
    let ordinary = ordinary as f32;
    holes(status) > ordinary / (100.0 + ordinary) + reordered.max(0.0)
}

/// The parity, in percent of the data, for blocks that lose `lost_share` of their packets: room
/// for 1.4 times that and 8 points more, since a burst is not even. 0 for no known share.
pub fn percent_for(lost_share: f32) -> usize {
    if lost_share.is_nan() || lost_share <= 0.0 {
        return 0;
    }
    let parity = (1.4 * lost_share + 0.08).min(0.9);
    ((100.0 * parity / (1.0 - parity)).ceil() as usize).min(MAX_PERCENT)
}

/// The encoder's rate under a raise: with the raised parity it makes what `kbps` makes with the
/// ordinary one.
pub fn encoder_kbps(kbps: u32, ordinary: usize, raised: usize) -> u32 {
    if raised <= ordinary || kbps == 0 {
        return kbps;
    }
    (u64::from(kbps) * (100 + ordinary as u64) / (100 + raised as u64)).max(1) as u32
}

/// Packets of a picture of `shards` data packets with `percent` parity, as it is laid out.
pub fn picture_packets(shards: usize, percent: usize, minimum: usize) -> usize {
    let (blocks, percent) = conventional_fec(shards, percent, minimum);
    let aligned = shards.div_ceil(blocks.max(1));
    (0..blocks)
        .map(|block| shards.saturating_sub(block * aligned).min(aligned))
        .filter(|&data| data > 0)
        .map(|data| data + fec_parameters(data, percent, minimum).0)
        .sum()
}

/// The parity a picture of `shards` data packets carries under a raise: as much as keeps it
/// within `limit` packets and as its blocks have room for, never less than the `ordinary` share.
pub fn picture_percent(
    ordinary: usize,
    raised: usize,
    shards: usize,
    minimum: usize,
    limit: usize,
) -> usize {
    let most = picture_packets(shards, ordinary, minimum).max(limit);
    let (mut fits, mut above) = (ordinary, raised.max(ordinary) + 1);
    while above - fits > 1 {
        let percent = fits.midpoint(above);
        if picture_packets(shards, percent, minimum) <= most {
            fits = percent;
        } else {
            above = percent;
        }
    }
    conventional_fec(shards, fits, minimum).1.max(ordinary)
}

/// The running average of the pictures' packets on the wire, over about 32 of them. A picture
/// counts once: the sender may announce it before it goes out and correct it afterwards.
#[derive(Clone, Copy, Debug, Default)]
pub struct Average {
    /// Packets in 1/256.
    packets: u32,
    last: Option<u32>,
}

impl Average {
    pub fn note(&mut self, frame: u32, packets: usize) {
        if packets == 0 || self.last.replace(frame) == Some(frame) {
            return;
        }
        let sample = u32::try_from(packets).unwrap_or(u32::MAX).min(1 << 20) * 256;
        self.packets = match self.packets {
            0 => sample,
            average => average + sample / 32 - average / 32,
        };
    }

    pub fn packets(&self) -> usize {
        self.packets as usize / 256
    }
}

/// Whether a raise is on, how high and until when.
#[derive(Clone, Copy, Debug, Default)]
pub struct BurstParity {
    raise: Option<(usize, Instant)>,
}

impl BurstParity {
    /// The raised share, if one is on.
    pub fn percent(&self) -> Option<usize> {
        self.raise.map(|(percent, _)| percent)
    }

    /// The client could not rebuild a block that lost `lost_share` of its packets: starts a
    /// raise over the `ordinary` share, or lifts and extends the one that is on.
    pub fn on_lost(&mut self, ordinary: usize, lost_share: f32, now: Instant) {
        let running = self.running(now);
        let percent = percent_for(lost_share).max(running.unwrap_or(0));
        self.raise = (percent > ordinary).then_some((percent, now + HOLD));
    }

    /// A block was rebuilt that ordinary parity would have lost ([`needed_raise`]): the burst
    /// goes on. A block sent with a raise can be reported after it ended, and starts none.
    pub fn on_saved(&mut self, now: Instant) {
        if self.running(now).is_some()
            && let Some((_, until)) = &mut self.raise
        {
            *until = now + HOLD;
        }
    }

    /// Ends a raise whose time is up. Returns whether it did.
    pub fn tick(&mut self, now: Instant) -> bool {
        let ended = self.raise.is_some() && self.running(now).is_none();
        if ended {
            self.raise = None;
        }
        ended
    }

    fn running(&self, now: Instant) -> Option<usize> {
        self.raise
            .filter(|&(_, until)| now < until)
            .map(|(percent, _)| percent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(data: u16, parity: u16, received: u16, holes: u16) -> Status {
        Status {
            frame: 1,
            highest_received: 0,
            next_contiguous: 0,
            missing_before_highest: holes,
            data,
            parity,
            received_data: received.min(data),
            received_parity: received.saturating_sub(data),
            percentage: 20,
            block: 0,
            blocks: 1,
        }
    }

    /// xorshift32: the same numbers everywhere.
    fn random(seed: &mut u32) -> u32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        *seed
    }

    #[test]
    fn the_first_loss_raises_and_the_last_one_lets_go() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut burst = BurstParity::default();
        assert_eq!(burst.percent(), None);
        burst.on_saved(start);
        assert_eq!(burst.percent(), None, "a rebuilt block starts nothing");
        // A fifth of the packets lost: 1.4 * 0.2 + 0.08 = 36 % of them are parity.
        burst.on_lost(20, 0.2, start);
        assert_eq!(burst.percent(), Some(57));
        // A thinner loss keeps the share, a denser one lifts it to the most there is.
        burst.on_lost(20, 0.17, at(300));
        assert_eq!(burst.percent(), Some(57));
        assert!(!burst.tick(at(899)));
        burst.on_lost(20, 0.6, at(899));
        assert_eq!(burst.percent(), Some(MAX_PERCENT));
        // Blocks only the raise saved carry it on.
        burst.on_saved(at(1_400));
        assert!(!burst.tick(at(1_999)));
        assert!(burst.tick(at(2_000)));
        assert_eq!(burst.percent(), None);
        assert!(!burst.tick(at(2_100)));
        // A late report of a saved block does not start it again.
        burst.on_saved(at(2_100));
        assert_eq!(burst.percent(), None);
    }

    #[test]
    fn a_raise_left_unticked_does_not_carry_its_share_into_the_next_burst() {
        let start = Instant::now();
        let mut burst = BurstParity::default();
        burst.on_lost(10, 0.6, start);
        assert_eq!(burst.percent(), Some(MAX_PERCENT));
        burst.on_saved(start + HOLD);
        burst.on_lost(10, 0.1, start + Duration::from_secs(9));
        assert_eq!(burst.percent(), Some(29));
        // Parity the user already set as high needs no raise.
        burst.on_lost(45, 0.1, start + Duration::from_secs(20));
        assert_eq!(burst.percent(), None);
        for unknown in [0.0, -1.0, f32::NAN] {
            assert_eq!(percent_for(unknown), 0);
        }
    }

    #[test]
    fn the_reported_share_counts_holes_and_not_what_is_still_on_its_way() {
        // 100 + 20 sent, 60 came with 40 holes between them.
        assert_eq!(lost_share(&status(100, 20, 60, 40)), 0.4);
        // The report went out after 30 packets without a hole: the block is lost all the same,
        // so at least its parity was.
        assert_eq!(lost_share(&status(100, 20, 30, 0)), 20.0 / 120.0);
        assert_eq!(lost_share(&status(1, 0, 0, 0)), 0.0);

        // Rebuilt from 100 of 180: 25 holes are a fifth of what was seen, more than 20 % parity
        // fills (a sixth), unless this path delivers that many late.
        let saved = status(100, 80, 100, 25);
        assert!(needed_raise(&saved, 20, 0.0));
        assert!(!needed_raise(&saved, 20, 0.05));
        assert!(!needed_raise(&saved, 30, 0.0));
        assert!(!needed_raise(&status(100, 80, 100, 0), 5, 0.0));
    }

    #[test]
    fn the_encoder_gives_up_what_the_parity_takes() {
        assert_eq!(encoder_kbps(30_000, 20, 80), 20_000);
        assert_eq!(encoder_kbps(30_000, 20, 20), 30_000);
        assert_eq!(encoder_kbps(30_000, 50, 20), 30_000);
        assert_eq!(encoder_kbps(0, 20, 80), 0);
        assert_eq!(encoder_kbps(1, 0, 80), 1);
    }

    /// The promise to a full link: whatever a picture's size, the raise never puts it over both
    /// what it has without a raise and what is allowed.
    #[test]
    fn no_picture_grows_past_its_ordinary_size_or_the_limit() {
        let mut seed = 0x9e37_79b9;
        for _ in 0..20_000 {
            let shards = 1 + random(&mut seed) as usize % 1_020;
            let ordinary = random(&mut seed) as usize % 50;
            let raised = random(&mut seed) as usize % (MAX_PERCENT + 1);
            let minimum = random(&mut seed) as usize % 3;
            let limit = random(&mut seed) as usize % 1_500;
            let percent = picture_percent(ordinary, raised, shards, minimum, limit);
            let packets = picture_packets(shards, percent, minimum);
            let without = picture_packets(shards, ordinary, minimum);
            assert!((ordinary..=raised.max(ordinary)).contains(&percent));
            assert!(
                packets <= without.max(limit),
                "{shards} data packets, {ordinary} to {raised} %: {packets} packets, \
                 {without} without a raise, limit {limit}"
            );
            // With room for all of it, all goes in that the blocks can take.
            assert_eq!(
                picture_percent(ordinary, raised, shards, minimum, usize::MAX),
                conventional_fec(shards, raised.max(ordinary), minimum)
                    .1
                    .max(ordinary)
            );
        }
    }

    /// A larger share than its four blocks take would show as error correction the stream's
    /// settings had to reduce, which they did not.
    #[test]
    fn a_large_picture_asks_for_no_more_than_its_blocks_take() {
        let percent = picture_percent(20, 80, 600, 0, 1_080);
        assert!((60..80).contains(&percent), "{percent}");
        assert_eq!(conventional_fec(600, percent, 0), (4, percent));
    }

    /// The layout here is the one the packetizer sends.
    #[test]
    fn a_picture_is_counted_as_it_is_packetized() {
        for (bytes, fec_percent, min_fec) in [
            (900, 20, 2),
            (60_000, 57, 0),
            (250_000, 80, 2),
            (1_100_000, 80, 0),
        ] {
            let packetizer = crate::packet::VideoPacketizer {
                sequence: 0,
                frame: 1,
                iv_counter: 0,
                packet_size: 1_392,
                fec_percent,
                min_fec,
                key: None,
            };
            let layout = packetizer.block_layout(bytes);
            let shards = layout.iter().map(|(data, _)| data).sum();
            let packets: usize = layout.iter().map(|(data, parity)| data + parity).sum();
            assert_eq!(picture_packets(shards, fec_percent, min_fec), packets);
        }
    }

    #[test]
    fn the_average_follows_the_pictures_and_counts_each_once() {
        let mut average = Average::default();
        average.note(1, 0);
        assert_eq!(average.packets(), 0);
        average.note(1, 100);
        average.note(1, 5_000);
        assert_eq!(average.packets(), 100);
        for frame in 2..400 {
            average.note(frame, 300);
        }
        assert!((290..=300).contains(&average.packets()), "{average:?}");
        for frame in 400..800 {
            average.note(frame, 3);
        }
        assert!(average.packets() < 10, "{average:?}");
    }
}
