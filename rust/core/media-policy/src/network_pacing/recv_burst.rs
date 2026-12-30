//! Lets an ordinary picture that fits a client's small receive buffer leave at the route's pace.
//!
//! [`super::recv_buf_pace_cap_bps`] spreads every picture so that a client whose receive thread
//! stalls does not overflow its socket. A picture that fits the socket whole needs no spreading.
use super::{Pacer, RECV_BUF_DRAIN_WINDOW, overhead, recv_buf_burst_bytes};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// The largest picture, in wire bytes, sent at the route's pace to a client that granted
/// `recv_buf_kib`: half the grant. `None` for a buffer that is never capped.
///
/// Linux charges a datagram the memory its driver holds it in, against twice the grant. A
/// 1474-byte wire packet costs about 2.1 to 2.3 KB where the driver copies it and about 4.4 KB
/// where it takes a whole 4 KiB page. Half a grant of such page-sized packets fills about three
/// quarters of the socket. Three quarters of a grant would overflow it.
pub fn recv_burst_limit_bytes(recv_buf_kib: u32) -> Option<u64> {
    recv_buf_burst_bytes(recv_buf_kib).map(|burst| burst * 2 / 3)
}

/// Whether nearly every ordinary picture of a stream would fit, so that bursts make its delivery
/// steadier. Nearer the limits, pictures would alternate between the route's pace and the cap,
/// which arrives less evenly than capping them all. An average picture, and all the pictures that
/// start within one [`RECV_BUF_DRAIN_WINDOW`], must each leave a quarter of their limit free.
/// Whole pictures count, as in [`RecvBurst::admit`]: at 90 fps that is two, not 1.44.
pub fn recv_burst_suits(recv_buf_kib: u32, needed_bps: u64, period: Duration) -> bool {
    let (Some(limit), Some(window)) = (
        recv_burst_limit_bytes(recv_buf_kib),
        recv_buf_burst_bytes(recv_buf_kib),
    ) else {
        return false;
    };
    let average = needed_bps as f64 / 8. * period.as_secs_f64();
    let pictures = (RECV_BUF_DRAIN_WINDOW.as_secs_f64() / period.as_secs_f64()).ceil();
    average <= limit as f64 * 0.75 && pictures * average <= window as f64 * 0.75
}

/// Decides, picture by picture, whether one may skip the small-buffer cap. With automatic pacing
/// no 16 ms carries more than the cap allows, and a picture sent at the cap starts no earlier than
/// it did when every picture was capped, so a burst never adds to what follows it.
pub struct RecvBurst {
    recv_buf_kib: u32,
    /// Batches of the last [`RECV_BUF_DRAIN_WINDOW`]: when each left and its wire bytes.
    recent: VecDeque<(Instant, u64)>,
    /// Where the pacer would be had the bursts been capped.
    capped: Pacer,
}

impl RecvBurst {
    pub fn new(recv_buf_kib: u32, now: Instant) -> Self {
        Self {
            recv_buf_kib,
            recent: VecDeque::new(),
            capped: Pacer::new(now),
        }
    }

    /// Whether an ordinary picture of `wire_bytes` may leave at the route's pace.
    pub fn admit(&mut self, now: Instant, pacer: &Pacer, wire_bytes: u64) -> bool {
        let (Some(limit), Some(window)) = (
            recv_burst_limit_bytes(self.recv_buf_kib),
            recv_buf_burst_bytes(self.recv_buf_kib),
        ) else {
            return false;
        };
        let start = now.max(pacer.due);
        self.forget_before(start);
        let recent: u64 = self.recent.iter().map(|&(_, bytes)| bytes).sum();
        if wire_bytes > limit || recent.saturating_add(wire_bytes) > window {
            return false;
        }
        self.capped.due = self.capped.due.max(pacer.due);
        true
    }

    /// Before a picture sent at the cap: wait out the bursts before it.
    pub fn hold(&self, pacer: &mut Pacer) {
        pacer.due = pacer.due.max(self.capped.due);
    }

    /// Record a batch as [`Pacer::sent`] does. `capped_bps` is the cap a burst skipped.
    pub fn sent(
        &mut self,
        completed: Instant,
        payload: usize,
        packets: usize,
        ipv6: bool,
        capped_bps: Option<u64>,
    ) {
        if recv_buf_burst_bytes(self.recv_buf_kib).is_none() {
            return;
        }
        self.forget_before(completed);
        let wire = payload.saturating_add(packets.saturating_mul(overhead(ipv6)));
        self.recent.push_back((completed, wire as u64));
        if let Some(bps) = capped_bps {
            self.capped.sent(completed, payload, packets, ipv6, bps);
        }
    }

    fn forget_before(&mut self, now: Instant) {
        while self
            .recent
            .front()
            .is_some_and(|&(at, _)| now.saturating_duration_since(at) >= RECV_BUF_DRAIN_WINDOW)
        {
            self.recent.pop_front();
        }
    }
}
