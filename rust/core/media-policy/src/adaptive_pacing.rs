//! Loss-responsive packet spacing, independent of encoder bitrate.
//!
//! Start with room for the stream's wire demand, then cautiously probe the
//! route's ordinary ceiling. Validated video loss can reduce bursts, but never
//! below the current wire demand plus headroom. This is not a measurement of
//! path capacity: control pings establish activity, not successful video
//! delivery. Silence alone never authorizes faster probing.
use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::performance::Block;
use crate::rtt_floor::RttFloor;
mod post_loss;
mod rtt_watch;
mod wifi;
use post_loss::{PostLoss, PostLossConfig};
use rtt_watch::{QUEUE_DELAY_MARGIN, QueueWatch, RTT_FLOOR_BUCKETS, RTT_FLOOR_WINDOW};
pub use wifi::CarriedPace;
use wifi::WifiPace;

#[derive(Clone, Copy, Default)]
pub struct Traffic {
    pub frames: u64,
    pub bytes: u64,
    pub packets: u64,
    pub send_losses: u64,
}

/// Reason why automatic burst pacing changed its rate on a control tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PacingReason {
    /// Clean startup feedback allowed a tentative headroom step.
    StartupHeadroom,
    /// Clean post-recovery feedback allowed a tentative probe step.
    RecoveryProbe,
    /// A tentative increase met loss and restored the previous stable rate.
    ProbeLoss,
    /// Sustained or unrecoverable frame loss cut the pacing rate in half.
    PacketLoss,
    /// Mild loss on a wireless client without a known link rate stepped pacing down.
    MinorLoss,
    /// Sustained RTT queue growth on an unknown-link wireless route stepped pacing down.
    QueueDelay,
    /// Control-channel liveness or RTT feedback cleared on an unknown-link wireless route.
    HeadroomCleared,
}

impl PacingReason {
    /// Stable log key for this pacing transition reason.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StartupHeadroom => "startup_headroom",
            Self::RecoveryProbe => "recovery_probe",
            Self::ProbeLoss => "probe_loss",
            Self::PacketLoss => "packet_loss",
            Self::MinorLoss => "minor_loss",
            Self::QueueDelay => "queue_delay",
            Self::HeadroomCleared => "headroom_cleared",
        }
    }
}

/// One pacing rate step returned by [`AdaptivePacing::tick_step`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PacingStep {
    pub old_bps: u64,
    pub new_bps: u64,
    pub reason: PacingReason,
    /// True when `reason` differs from the previous logged step's reason.
    pub reason_changed: bool,
}

const REPORTED_TABLE_LEN: usize = 1024;
const REPORTED_TABLE_MASK: usize = REPORTED_TABLE_LEN - 1;
type ReportedSlots = [Option<(u32, bool)>; REPORTED_TABLE_LEN];

/// O(1) deduplication and amortized O(1) expiry for recently reported frames
/// (`recent_frames <= 1024`). Direct-mapped by `frame & 1023` because no two
/// live frames within a window of at most 1024 can collide modulo 1024.
struct ReportedFrames {
    order: VecDeque<u32>,
    slots: Option<Box<ReportedSlots>>,
}

impl ReportedFrames {
    fn new() -> Self {
        Self {
            order: VecDeque::new(),
            slots: None,
        }
    }

    /// Expires entries outside `recent_frames` of `last_sent` and records
    /// `frame`. Returns `(newly_lost, newly_failed)`.
    fn record(
        &mut self,
        frame: u32,
        last_sent: u32,
        recent_frames: u32,
        failed: bool,
    ) -> (bool, bool) {
        let slots = self
            .slots
            .get_or_insert_with(|| Box::new([None; REPORTED_TABLE_LEN]));
        while let Some(&old) = self.order.front() {
            if last_sent.wrapping_sub(old) < recent_frames {
                break;
            }
            self.order.pop_front();
            let old_idx = (old as usize) & REPORTED_TABLE_MASK;
            if let Some((cur, _)) = slots[old_idx]
                && cur == old
            {
                slots[old_idx] = None;
            }
        }
        let idx = (frame as usize) & REPORTED_TABLE_MASK;
        if let Some((seen, was_failed)) = &mut slots[idx]
            && *seen == frame
            && last_sent.wrapping_sub(*seen) < recent_frames
        {
            if failed && !*was_failed {
                *was_failed = true;
                return (false, true);
            }
            return (false, false);
        }
        slots[idx] = Some((frame, failed));
        self.order.push_back(frame);
        (true, failed)
    }
}

pub struct AdaptivePacing {
    enabled: bool,
    initialized: bool,
    startup: bool,
    wireless_unknown_link: bool,
    route_ceiling: u64,
    ceiling: u64,
    floor: u64,
    limit: Option<u64>,
    last_sample: Option<(Instant, Traffic)>,
    last_ping: Option<Instant>,
    /// Lowest RTT per second over [`RTT_FLOOR_WINDOW`], oldest first.
    rtt_floor: RttFloor,
    /// Feedback at/before this frame describes the previous rate.
    after_frame: Option<u32>,
    /// Recent frames may report their blocks out of order. Retain whether a
    /// failed block was already counted, independently of a recovered block.
    reported_frames: ReportedFrames,
    lost_frames: u32,
    failed_frames: u32,
    lost_packets: u64,
    any_loss: bool,
    clean_since: Option<Instant>,
    unhealthy_since: Option<(PacingReason, Instant)>,
    queue_watch: Option<QueueWatch>,
    last_logged_reason: Option<PacingReason>,
    /// A rate increase is tentative until its feedback interval has elapsed.
    probe: Option<Probe>,
    /// Stable wired rate and host send-loss count before a budget change
    /// retracted the probe. Only the control thread sees the next count.
    retracted_wired_probe: Option<(u64, u64)>,
    /// A changed wire budget invalidates feedback for the old rate. The
    /// control loop supplies the new sent-frame fence before sampling again.
    awaiting_fence: bool,
    recovery_hold: Duration,
    /// Unknown-link Wi-Fi: the pace to return to and what the link carried.
    wifi: WifiPace,
    /// Wired post-loss refinement (`None` for Wi-Fi/`Always`/`Off`).
    post_loss: Option<PostLoss>,
}

struct Probe {
    stable: u64,
    started: Instant,
    settle: Duration,
}

impl Default for AdaptivePacing {
    fn default() -> Self {
        Self::new(false)
    }
}

impl AdaptivePacing {
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            initialized: false,
            startup: enabled,
            wireless_unknown_link: false,
            route_ceiling: 0,
            ceiling: 0,
            floor: 0,
            limit: None,
            last_sample: None,
            last_ping: None,
            rtt_floor: RttFloor::new(RTT_FLOOR_WINDOW, RTT_FLOOR_BUCKETS),
            after_frame: None,
            reported_frames: ReportedFrames::new(),
            lost_frames: 0,
            failed_frames: 0,
            lost_packets: 0,
            any_loss: false,
            clean_since: None,
            unhealthy_since: None,
            queue_watch: None,
            last_logged_reason: None,
            probe: None,
            retracted_wired_probe: None,
            awaiting_fence: false,
            recovery_hold: wifi::SHORTEST_HOLD,
            wifi: WifiPace::default(),
            post_loss: None,
        }
    }

    /// Start adaptive pacing after sustained loss, seeded at twice the bitrate
    /// and fenced so reports up to `after_frame` from the prior rate cannot
    /// trigger an immediate cut.
    pub fn new_after_loss(after_frame: Option<u32>, failed_bps: Option<u64>) -> Self {
        Self::new_after_loss_with(after_frame, failed_bps, PostLossConfig::DEFAULT)
    }

    /// Tell a stream that has not started the pace an earlier one's link carried
    /// ([`Self::carried`]). Start-up takes the same steps, but watches each only for the
    /// feedback delay up to that pace, so it gets there in under a second. A packet lost on the
    /// way or within the half second after it returns to the ordinary start.
    pub fn start_towards(&mut self, carried_bps: u64) {
        if !self.initialized {
            self.wifi.known = carried_bps;
        }
    }

    /// What this stream's Wi-Fi link carried; `None` for a route this does not describe.
    pub fn carried(&self) -> Option<CarriedPace> {
        (self.enabled && self.wifi_pacing()).then_some(self.wifi.carried)
    }

    /// Whether the route is a wireless one of unknown speed, outside wired post-loss pacing.
    fn wifi_pacing(&self) -> bool {
        self.wireless_unknown_link && self.post_loss.is_none()
    }

    /// Whether start-up is still at a pace an earlier stream's link carried.
    fn known_pace(&self) -> bool {
        self.startup && self.wifi_pacing() && self.current() <= self.wifi.known
    }

    /// How long start-up watches the present pace: only for the feedback delay while its next
    /// step stays within the pace an earlier stream's link carried.
    fn startup_wait(&self, rtt: Duration) -> Duration {
        let next = self.current().saturating_add(self.current() / 8);
        if self.known_pace() && next.min(self.ceiling) <= self.wifi.known {
            feedback_delay(rtt)
        } else {
            startup_feedback_wait(rtt)
        }
    }

    /// Packets were lost while start-up hurried. None of its steps was watched for long, and a
    /// late report can be about any of them, so all are taken back.
    fn hurry_failed(&mut self, at: Option<Instant>, encoder_kbps: u32) {
        let seed = self.seed_rate(encoder_kbps);
        self.wifi.known_pace_failed();
        self.reject_step(at, seed, false, self.lost_frames == 1);
        self.probe = None;
        self.limit = Some(seed);
        self.clean_since = None;
        self.awaiting_fence = true;
    }

    /// A remembered route starts probing without a failure on this path yet.
    pub fn remembered(after_frame: Option<u32>) -> Self {
        let mut pacing = Self::new_after_loss(after_frame, None);
        pacing.post_loss.as_mut().unwrap().inherited = true;
        pacing
    }

    /// The first live failure supersedes inherited evidence. Restart the
    /// sampling window and fence, keeping any tighter ceiling learned here.
    pub fn confirm_remembered_loss(
        &mut self,
        after_frame: Option<u32>,
        sent_bps: Option<u64>,
    ) -> bool {
        let Some(mut loss) = self.post_loss.filter(|loss| loss.inherited) else {
            return false;
        };
        loss.inherited = false;
        loss.failed_bps = sent_bps.or_else(|| self.initialized.then(|| self.current()));
        loss.clear_keyframe_failed();
        *self = Self {
            post_loss: Some(loss),
            after_frame,
            ..Self::new(true)
        };
        true
    }

    /// Start post-loss adaptive pacing with an explicit [`PostLossConfig`].
    pub(self) fn new_after_loss_with(
        after_frame: Option<u32>,
        failed_bps: Option<u64>,
        config: PostLossConfig,
    ) -> Self {
        let mut pacing = Self::new(true);
        pacing.after_frame = after_frame;
        pacing.post_loss = Some(PostLoss::new(failed_bps, config));
        pacing
    }

    /// Update the active FEC percentage (used by post-loss low-FEC probe guards).
    pub fn set_fec_percent(&mut self, fec_percent: usize) {
        if let Some(post_loss) = &mut self.post_loss {
            post_loss.set_fec_percent(fec_percent);
        }
    }

    /// Mark whether this stream goes to a wireless client whose downstream link
    /// speed is unknown, enabling step-down when headroom triggers clear.
    pub fn set_wireless_unknown_link(&mut self, wireless_unknown_link: bool) {
        self.wireless_unknown_link = wireless_unknown_link;
        if !wireless_unknown_link {
            self.unhealthy_since = None;
            self.queue_watch = None;
        }
    }

    fn seed_rate(&self, encoder_kbps: u32) -> u64 {
        u64::from(encoder_kbps)
            .saturating_mul(2000)
            .clamp(self.floor, self.ceiling)
    }

    /// Whether this controller owns the stream's pacing.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    fn effective_ceiling(
        wireless_unknown_link: bool,
        post_loss: Option<&PostLoss>,
        route_ceiling: u64,
        needed: u64,
        encoder_kbps: u32,
    ) -> u64 {
        let route_ceiling = post_loss.map_or(route_ceiling.max(1), |p| {
            p.ceiling(route_ceiling, needed, encoder_kbps)
        });
        if wireless_unknown_link {
            crate::network_pacing::wireless_unknown_link_ceiling_bps(
                route_ceiling,
                encoder_kbps,
                needed,
            )
        } else {
            route_ceiling
        }
    }

    fn refresh_bounds(&mut self, needed: u64, encoder_kbps: u32) {
        self.ceiling = Self::effective_ceiling(
            self.wireless_unknown_link,
            self.post_loss.as_ref(),
            self.route_ceiling,
            needed,
            encoder_kbps,
        );
        self.floor = needed
            .saturating_add(needed / 4)
            .max(1_000_000)
            .min(self.ceiling);
    }

    /// Refresh on each frame: FEC, FPS, bitrate and the route can change.
    /// The physical/configured ceiling wins when the requested stream cannot
    /// fit. The caller reports that shortfall; this controller cannot fix it.
    pub fn rate(&mut self, route_ceiling: u64, needed: u64, encoder_kbps: u32) -> u64 {
        let previous_rate = self.current();
        let previous_route_ceiling = self.route_ceiling;
        let previous_ceiling = self.ceiling;
        let previous_floor = self.floor;
        self.route_ceiling = route_ceiling.max(1);
        self.refresh_bounds(needed, encoder_kbps);
        if !self.enabled {
            return route_ceiling;
        }
        if !self.initialized {
            self.initialized = true;
            self.limit = Some(self.seed_rate(encoder_kbps));
        } else if self.route_ceiling != previous_route_ceiling
            || self.ceiling != previous_ceiling
            || self.floor != previous_floor
        {
            let route_changed = self.route_ceiling != previous_route_ceiling;
            if route_changed {
                self.wifi.forget();
                // Route activity and RTT from before a changed route ceiling do
                // not validate probing the replacement route.
                self.last_ping = None;
                self.rtt_floor.clear();
                self.unhealthy_since = None;
                self.queue_watch = None;
            }
            if self.ceiling > previous_ceiling && self.limit.is_none() {
                // A newly faster ceiling says nothing about downstream
                // capacity. Keep the previously confirmed rate and probe the
                // extra headroom using fresh evidence, without reseeding.
                self.limit = Some(previous_rate);
                self.startup = !self.any_loss;
            }
            // A tentative faster rate has not earned promotion. Retain its
            // preceding rate, adjusted for the new demand, and gather fresh
            // evidence instead of confirming across a changed wire budget.
            if self.any_loss && self.wifi.hurried.is_some() {
                self.hurry_failed(self.last_sample.map(|(at, _)| at), encoder_kbps);
                if self.startup {
                    self.last_sample = None;
                }
            }
            let retracted_probe = if let Some(probe) = self.probe.take() {
                self.limit = Some(probe.stable);
                if self.post_loss.is_some() {
                    self.retracted_wired_probe = self
                        .last_sample
                        .map(|(_, before)| (probe.stable, before.send_losses));
                }
                if self.any_loss {
                    // The same report may raise FEC before the control loop
                    // samples it. A changed wire floor must not erase this
                    // failed probe or restart fast startup probing.
                    self.reject_step(
                        self.last_sample.map(|(at, _)| at),
                        probe.stable,
                        self.single_repair(),
                        self.startup
                            && self.lost_frames == 1
                            && probe.stable == self.seed_rate(encoder_kbps),
                    );
                    if self.startup {
                        // A retracted Wi-Fi step must earn its first clean
                        // half-second at the new demand, even on a retry.
                        self.last_sample = None;
                    }
                    if self.post_loss.is_some() {
                        self.refresh_bounds(needed, encoder_kbps);
                    }
                }
                true
            } else {
                false
            };
            if let Some(limit) = &mut self.limit {
                *limit = (*limit).clamp(self.floor, self.ceiling);
            }
            let next_rate = self.current();
            if route_changed {
                self.clean_since = None;
                self.last_sample = None;
                self.awaiting_fence = true;
            } else {
                if retracted_probe || next_rate != previous_rate {
                    self.clean_since = None;
                }
                if retracted_probe || next_rate > previous_rate {
                    self.awaiting_fence = true;
                }
            }
        }
        if let Some(limit) = &mut self.limit {
            let next = (*limit).clamp(self.floor, self.ceiling);
            if next != *limit {
                self.probe = None;
                self.clean_since = None;
            }
            *limit = next;
        }
        self.current()
    }

    /// Preview the rate for a possible frame without changing the sender's
    /// demand, tentative probe or feedback fence. Encoder recovery caps use
    /// more parity than ordinary frames; querying that budget must not reset
    /// the controller's evidence on every input picture.
    pub fn preview_rate(&self, route_ceiling: u64, needed: u64, encoder_kbps: u32) -> u64 {
        self.preview_rate_for(
            route_ceiling,
            needed,
            encoder_kbps,
            self.wireless_unknown_link,
        )
    }

    /// Like [`Self::preview_rate`], evaluating the effective ceiling for the
    /// caller's current `wireless_unknown_link` state without mutating `self`.
    pub fn preview_rate_for(
        &self,
        route_ceiling: u64,
        needed: u64,
        encoder_kbps: u32,
        wireless_unknown_link: bool,
    ) -> u64 {
        if !self.enabled {
            return route_ceiling;
        }
        let route_ceiling = route_ceiling.max(1);
        let ceiling = Self::effective_ceiling(
            wireless_unknown_link,
            self.post_loss.as_ref(),
            route_ceiling,
            needed,
            encoder_kbps,
        );
        let floor = needed
            .saturating_add(needed / 4)
            .max(1_000_000)
            .min(ceiling);
        let limit = if !self.initialized {
            Some(u64::from(encoder_kbps).saturating_mul(2000))
        } else if route_ceiling != self.route_ceiling
            || ceiling != self.ceiling
            || floor != self.floor
        {
            // A changed budget retracts an unconfirmed probe. A confirmed
            // fast route retains its previous ceiling when the route grows.
            self.probe.as_ref().map(|probe| probe.stable).or_else(|| {
                self.limit
                    .or_else(|| (ceiling > self.ceiling).then(|| self.current()))
            })
        } else {
            self.limit
        };
        limit.map_or(ceiling, |limit| limit.clamp(floor, ceiling))
    }

    fn current(&self) -> u64 {
        self.limit.unwrap_or(self.ceiling)
    }

    fn single_repair(&self) -> bool {
        !self.startup && self.failed_frames == 0 && self.lost_packets == 1
    }

    fn reject_step(
        &mut self,
        at: Option<Instant>,
        stable: u64,
        single_repair: bool,
        one_startup_picture: bool,
    ) {
        let retry = self.wifi_pacing() && one_startup_picture && self.wifi.can_retry();
        self.wifi.step_failed(at);
        if retry {
            // One picture says to undo the increase. It takes another to show
            // that even the ordinary, half-second steps are too fast.
            self.startup = true;
        } else {
            self.reject_probe(stable, single_repair);
        }
    }

    fn reject_probe(&mut self, stable: u64, single_repair: bool) {
        self.startup = false;
        self.recovery_hold = (self.recovery_hold * 2).min(Duration::from_secs(60));
        if let Some(post_loss) = &mut self.post_loss {
            post_loss.on_probe_loss(stable, single_repair);
            self.ceiling = post_loss.cap_ceiling(self.ceiling, self.floor);
        }
    }

    pub fn on_ping(&mut self, now: Instant, payload: &[u8]) {
        if self.enabled && crate::network_pacing::is_periodic_ping(payload) {
            self.last_ping = Some(now);
        }
    }

    /// Call only after protocol validation and block deduplication. Count
    /// distinct lost frames, not their (up to four) block reports. Delayed
    /// reports must not penalize the replacement rate for an earlier burst.
    pub fn on_block(&mut self, frame: u32, last_sent: u32, period: Duration, block: Block) {
        self.on_block_kind(frame, last_sent, period, block, false);
    }

    /// Like [`Self::on_block`], with whether `frame` was sent as a keyframe.
    pub fn on_block_kind(
        &mut self,
        frame: u32,
        last_sent: u32,
        period: Duration,
        block: Block,
        keyframe: bool,
    ) {
        let recent_frames =
            (Duration::from_secs(2).as_nanos() / period.as_nanos().max(1)).clamp(1, 1024) as u32;
        if !self.enabled
            || self.awaiting_fence
            || last_sent.wrapping_sub(frame) >= recent_frames
            || self
                .after_frame
                .is_some_and(|after| !crate::network_pacing::newer_frame(frame, after))
            || matches!(block, Block::Clean | Block::Recovered { lost: 0, .. })
        {
            return;
        }
        // Losing the very first picture after a step is stronger evidence:
        // a shallow access point can overflow on the first larger batch.
        if self.wifi.first_picture == Some(frame) {
            self.wifi.first_picture = None;
        }
        self.any_loss = true;
        self.clean_since = None;
        if let Block::Recovered { lost, .. } = block {
            self.lost_packets = self.lost_packets.saturating_add(u64::from(lost));
        }
        let failed = matches!(block, Block::Unrecoverable);
        let (newly_lost, newly_failed) =
            self.reported_frames
                .record(frame, last_sent, recent_frames, failed);
        if newly_lost {
            self.lost_frames = self.lost_frames.saturating_add(1);
        }
        if newly_failed {
            self.failed_frames = self.failed_frames.saturating_add(1);
            if let Some(post_loss) = &mut self.post_loss {
                post_loss.on_failed_block(keyframe);
            }
        }
    }

    /// The control loop supplies counters and ENet RTT, never the send loop.
    /// Outside tentative probes, cuts require two distinct failed frames, or
    /// multiple recovered frames missing at least 2% of all sent packets.
    /// Sparse, fully repaired losses therefore don't ratchet every connection
    /// to the floor; any loss can reject an unconfirmed increase.
    pub fn tick(
        &mut self,
        now: Instant,
        traffic: Traffic,
        last_sent: Option<u32>,
        period: Duration,
        encoder_kbps: u32,
        rtt: Duration,
    ) -> Option<(u64, u64)> {
        self.tick_step(now, traffic, last_sent, period, encoder_kbps, rtt)
            .map(|step| (step.old_bps, step.new_bps))
    }

    /// Like [`Self::tick`], also reporting the trigger reason and whether the
    /// reason changed since the previous logged step.
    pub fn tick_step(
        &mut self,
        now: Instant,
        traffic: Traffic,
        last_sent: Option<u32>,
        period: Duration,
        encoder_kbps: u32,
        rtt: Duration,
    ) -> Option<PacingStep> {
        if !self.enabled || self.ceiling == 0 {
            return None;
        }
        if self.awaiting_fence {
            // A retraction can precede either the repair report or the
            // counter sample. Charge a simultaneous refusal to the old
            // probe before fencing it, without backing off twice.
            if let Some((stable, before)) = self.retracted_wired_probe.take()
                && traffic.send_losses > before
            {
                if self.any_loss {
                    if let Some(post_loss) = &mut self.post_loss {
                        post_loss.on_probe_loss(stable, false);
                    }
                } else {
                    self.reject_probe(stable, false);
                }
            }
            self.awaiting_fence = false;
            self.after_frame = last_sent;
            self.lost_frames = 0;
            self.failed_frames = 0;
            self.lost_packets = 0;
            self.any_loss = false;
            if let Some(post_loss) = &mut self.post_loss {
                post_loss.clear_keyframe_failed();
            }
        }
        let Some((previous, before)) = self.last_sample else {
            self.last_sample = Some((now, traffic));
            return None;
        };
        if let Some(hurried) = self.wifi.hurried {
            if self.any_loss {
                let old = self.current();
                self.hurry_failed(Some(now), encoder_kbps);
                if self.startup {
                    self.last_sample = Some((now, traffic));
                }
                return self.changed(old, PacingReason::ProbeLoss);
            }
            if now.saturating_duration_since(hurried) >= startup_feedback_wait(rtt) {
                self.wifi.hurried = None;
            }
        }
        let elapsed = now.saturating_duration_since(previous);
        // A validated loss during a tentative increase need not wait for a
        // full sampling window before restoring the preceding rate.
        let probe_loss = self.probe.is_some() && self.any_loss;
        let known_pace = self.known_pace();
        let startup_wait = self.startup_wait(rtt);
        // Two failed pictures count together however soon start-up looks again.
        let window = if self.any_loss {
            STARTUP_WINDOW
        } else {
            startup_wait.min(STARTUP_WINDOW)
        };
        if elapsed < window && !probe_loss {
            return None;
        }
        self.last_sample = Some((now, traffic));
        let frames = traffic.frames.saturating_sub(before.frames);
        let packets = traffic.packets.saturating_sub(before.packets);
        let loss = std::mem::take(&mut self.any_loss) || traffic.send_losses > before.send_losses;
        let keyframe_failed = self
            .post_loss
            .as_mut()
            .is_some_and(PostLoss::take_keyframe_failed);
        let single_repair = self.single_repair() && traffic.send_losses == before.send_losses;
        // Only retry a return to the initial pace. Losing a packet above a
        // confirmed step can identify the capacity of a shallow queue.
        let one_startup_picture = self.startup
            && self.lost_frames == 1
            && traffic.send_losses == before.send_losses
            && self
                .probe
                .as_ref()
                .is_some_and(|p| p.stable == self.seed_rate(encoder_kbps));
        let failed_picture = self.failed_frames != 0;
        let substantial = keyframe_failed
            || self.failed_frames >= 2
            || (self.lost_frames >= 2 && packets > 0 && self.lost_packets >= packets.div_ceil(50));
        self.lost_frames = 0;
        self.failed_frames = 0;
        self.lost_packets = 0;
        let old = self.current();
        let recent = elapsed <= Duration::from_secs(2);
        let ping = self
            .last_ping
            .is_some_and(|at| now.saturating_duration_since(at) < Duration::from_secs(2));
        if ping && !rtt.is_zero() {
            self.observe_rtt(now, rtt);
        }
        let rtt_floor = self.rtt_floor();
        let queued = rtt_floor.is_some_and(|floor| {
            !rtt.is_zero() && rtt > floor.saturating_add((floor / 2).max(Duration::from_millis(8)))
        });
        let mut reason = None;
        let wifi_pacing = self.wifi_pacing();
        let retry_failed = recent
            && (frames > 0 || probe_loss)
            && self.post_loss.as_mut().is_some_and(|p| {
                p.limit_failed(now, old, loss, failed_picture && self.probe.is_none())
            });
        if (substantial || retry_failed || (self.probe.is_some() && loss))
            && recent
            && (frames > 0 || probe_loss)
        {
            self.unhealthy_since = None;
            self.queue_watch = None;
            if known_pace {
                self.wifi.known_pace_failed();
            }
            if wifi_pacing && self.probe.is_none() {
                // At the slowest pace a loss says nothing against a faster one.
                self.wifi.lost(now, old, self.ceiling, old > self.floor);
                if queued {
                    self.wifi.forget();
                }
            }
            let next = if let Some(probe) = self.probe.take() {
                self.reject_step(Some(now), probe.stable, single_repair, one_startup_picture);
                reason = Some(PacingReason::ProbeLoss);
                probe.stable
            } else if retry_failed && !substantial {
                // No probe failed here. Keep the existing recovery interval.
                self.startup = false;
                if let Some(post_loss) = &self.post_loss {
                    self.ceiling = post_loss.cap_ceiling(self.ceiling, self.floor);
                }
                reason = Some(PacingReason::PacketLoss);
                self.ceiling
            } else {
                self.startup = false;
                reason = Some(PacingReason::PacketLoss);
                if let Some(post_loss) = &mut self.post_loss {
                    let next = post_loss.packet_loss_rate(old, self.floor, self.ceiling);
                    self.ceiling = post_loss.cap_ceiling(self.ceiling, self.floor);
                    next
                } else {
                    old / 2
                }
            };
            self.limit = Some(next.clamp(self.floor, self.ceiling));
            self.after_frame = last_sent;
            self.clean_since = None;
        } else {
            let busy = recent
                && crate::network_pacing::traffic_busy(
                    elapsed,
                    frames,
                    traffic.bytes.saturating_sub(before.bytes),
                    period,
                    encoder_kbps,
                    0.6,
                );
            let queue_excess = (busy && ping && !rtt.is_zero())
                .then_some(rtt_floor)
                .flatten()
                .and_then(|floor| {
                    let excess = rtt.saturating_sub(floor);
                    (excess > (floor / 2).max(QUEUE_DELAY_MARGIN)).then_some(excess)
                });
            if loss || !ping || !busy || rtt.is_zero() || queued {
                self.clean_since = None;
                if loss && wifi_pacing {
                    if known_pace {
                        self.wifi.known_pace_failed();
                    }
                    self.wifi.lost_little(now, old, self.ceiling);
                }
                if self.wireless_unknown_link {
                    let clear_reason = if loss {
                        Some(PacingReason::MinorLoss)
                    } else if queue_excess.is_some() {
                        Some(PacingReason::QueueDelay)
                    } else if !ping || rtt.is_zero() {
                        Some(PacingReason::HeadroomCleared)
                    } else {
                        None
                    };
                    let prior_queue_started = if clear_reason != Some(PacingReason::QueueDelay) {
                        self.queue_watch.take().map(|watch| watch.started)
                    } else {
                        None
                    };
                    if let Some(clear_reason) = clear_reason {
                        let ready = if let Some(excess) =
                            queue_excess.filter(|_| clear_reason == PacingReason::QueueDelay)
                        {
                            let prior_headroom_started = match self.unhealthy_since.take() {
                                Some((PacingReason::HeadroomCleared, at)) => Some(at),
                                _ => None,
                            };
                            self.advance_queue_watch(now, excess, prior_headroom_started)
                        } else {
                            let started = match self.unhealthy_since {
                                Some((prev, at)) if prev == clear_reason => at,
                                _ => {
                                    let at = if clear_reason == PacingReason::HeadroomCleared {
                                        prior_queue_started.unwrap_or(now)
                                    } else {
                                        now
                                    };
                                    self.unhealthy_since = Some((clear_reason, at));
                                    at
                                }
                            };
                            let hold = match clear_reason {
                                PacingReason::MinorLoss => Duration::ZERO,
                                _ => Duration::from_secs(2),
                            };
                            now.saturating_duration_since(started) >= hold
                        };
                        let baseline = self.seed_rate(encoder_kbps);
                        if old > baseline && ready {
                            let step = (old / 8).max(1_000_000);
                            let next = old
                                .saturating_sub(step)
                                .max(baseline)
                                .clamp(self.floor, self.ceiling);
                            if next < old {
                                self.limit = Some(next);
                                self.probe = None;
                                self.after_frame = last_sent;
                                if let Some(excess) = queue_excess
                                    .filter(|_| clear_reason == PacingReason::QueueDelay)
                                {
                                    self.queue_watch = Some(QueueWatch {
                                        started: now,
                                        min_excess: excess,
                                    });
                                } else {
                                    self.unhealthy_since = Some((clear_reason, now));
                                }
                                if matches!(
                                    clear_reason,
                                    PacingReason::MinorLoss | PacingReason::QueueDelay
                                ) {
                                    self.startup = false;
                                }
                                if clear_reason == PacingReason::QueueDelay {
                                    self.wifi.forget();
                                }
                                reason = Some(clear_reason);
                            }
                        }
                    } else {
                        self.unhealthy_since = None;
                    }
                }
            } else {
                self.unhealthy_since = None;
                self.queue_watch = None;
                if self.limit.is_some() {
                    // The counters describe the interval just completed. Startup
                    // can use that first active interval; recovery retains its
                    // longer quiet hold after an established loss.
                    let clean =
                        *self
                            .clean_since
                            .get_or_insert(if self.startup { previous } else { now });
                    if self.probe.as_ref().is_some_and(|probe| {
                        let settle = if self.startup || probe.settle < Duration::from_secs(2) {
                            probe.settle.max(startup_wait)
                        } else {
                            probe.settle
                        };
                        now.saturating_duration_since(probe.started.max(clean)) >= settle
                    }) {
                        self.probe = None;
                        if old == self.ceiling {
                            // A lower cut may have recovered to a learned wired
                            // limit. Keep sampling clean time there for a retry.
                            if !self.post_loss.is_some_and(|p| p.at_learned_limit(old)) {
                                self.limit = None;
                            }
                            self.startup = false;
                        }
                    }
                    let back_to = (wifi_pacing && !self.startup)
                        .then(|| self.wifi.target(old, self.ceiling))
                        .flatten();
                    let hold = if self.startup {
                        startup_wait
                    } else if back_to.is_some() {
                        wifi::RETURN_HOLD
                    } else {
                        self.recovery_hold.max(self.wifi.hold)
                    };
                    if self.probe.is_none() && now.saturating_duration_since(clean) >= hold {
                        if !self.post_loss.as_ref().is_none_or(PostLoss::probe_allowed) {
                            // Hold the current safe rate when low FEC leaves too little parity for probes.
                        } else if old < self.ceiling {
                            let step = if self.startup {
                                // Smaller probes leave ordinary FEC more room to
                                // repair losses while feedback returns. This is
                                // headroom, not a guarantee of loss-free probing.
                                (old / 8).max(1)
                            } else if let Some(target) = back_to {
                                // The link carried this pace until a loss that came alone.
                                (old / 8).max(1_000_000).min(target - old)
                            } else {
                                (old / 20).max(1_000_000)
                            };
                            reason = Some(if self.startup {
                                PacingReason::StartupHeadroom
                            } else {
                                PacingReason::RecoveryProbe
                            });
                            self.limit = Some(old.saturating_add(step).min(self.ceiling));
                            self.probe = Some(Probe {
                                stable: old,
                                started: now,
                                settle: if self.startup {
                                    // By now the new pace decides.
                                    self.startup_wait(rtt)
                                } else if back_to.is_some()
                                    || wifi_pacing
                                        && self.wifi.below_target(old, self.ceiling)
                                        && now.saturating_duration_since(clean)
                                            >= hold + Duration::from_secs(4)
                                        && rtt_floor.is_some_and(|floor| {
                                            rtt <= floor + Duration::from_millis(2)
                                        })
                                {
                                    // A lone loss, or known headroom after two ordinary
                                    // confirmations: at least one second and two round
                                    // trips for each step.
                                    wifi::RETURN_SETTLE.max(startup_feedback_wait(rtt))
                                } else {
                                    Duration::from_secs(2)
                                },
                            });
                            if wifi_pacing && self.startup {
                                self.wifi.first_picture = last_sent.map(|n| n.wrapping_add(1));
                            }
                            // A report about any step of a hurried start-up counts.
                            if self.wifi.hurried.is_none() {
                                self.after_frame = last_sent;
                            }
                            if self.known_pace() {
                                self.wifi.hurried = Some(now);
                            }
                        } else if self.startup {
                            // The initial wire-demand floor can already equal a
                            // low physical ceiling. Confirm it without probing.
                            self.limit = None;
                            self.startup = false;
                        } else if let Some(post_loss) = &mut self.post_loss {
                            post_loss.retry_after_clean(
                                old,
                                now,
                                now.saturating_duration_since(clean),
                            );
                        }
                    }
                }
                if wifi_pacing {
                    let clean = *self.clean_since.get_or_insert(now);
                    let confirmed = self
                        .probe
                        .as_ref()
                        .map_or_else(|| self.current(), |probe| probe.stable);
                    // A marginal link can pass a two-second probe until the
                    // next large picture. Retire the extra wait only after
                    // sustained clean video at the full confirmed pace.
                    if confirmed == self.ceiling
                        && now.saturating_duration_since(clean) >= Duration::from_secs(120)
                    {
                        self.recovery_hold = wifi::SHORTEST_HOLD;
                    }
                    self.wifi.held(now, clean, confirmed, self.ceiling);
                }
            }
        }
        self.changed(old, reason.unwrap_or(PacingReason::RecoveryProbe))
    }

    /// The step from `old` to the present pace, if there was one.
    fn changed(&mut self, old: u64, reason: PacingReason) -> Option<PacingStep> {
        let next = self.current();
        if next == old {
            return None;
        }
        let reason_changed = self.last_logged_reason != Some(reason);
        self.last_logged_reason = Some(reason);
        Some(PacingStep {
            old_bps: old,
            new_bps: next,
            reason,
            reason_changed,
        })
    }

    pub fn snapshot(&self) -> serde_json::Value {
        serde_json::json!({
            "automatic": self.enabled,
            "startup": self.startup,
            "wireless_unknown_link": self.wireless_unknown_link,
            "probing": self.probe.is_some(),
            "limited": self.enabled && self.current() < self.ceiling,
            "current_kbps": self.current() / 1000,
            "ceiling_kbps": self.ceiling / 1000,
            "wire_floor_kbps": self.floor / 1000,
            "recovery_hold_seconds": self.recovery_hold.max(self.wifi.hold).as_secs(),
        })
    }
}

/// The least time between two looks at the counters, and the least a start-up step is watched.
const STARTUP_WINDOW: Duration = Duration::from_millis(500);

/// How long a report of a lost packet can take: a client may notice only with the next picture.
fn feedback_delay(rtt: Duration) -> Duration {
    rtt.saturating_mul(2)
        .saturating_add(Duration::from_millis(100))
}

fn startup_feedback_wait(rtt: Duration) -> Duration {
    STARTUP_WINDOW.max(feedback_delay(rtt))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod dedup_tests {
    use super::*;

    #[test]
    fn reported_frames_dedup_and_expiry_match_vec_reference() {
        let mut fast = ReportedFrames::new();
        let mut ref_vec: Vec<(u32, bool)> = Vec::new();
        let mut ref_record = |frame: u32, last_sent: u32, recent: u32, failed: bool| {
            ref_vec.retain(|(seen, _)| last_sent.wrapping_sub(*seen) < recent);
            if let Some((_, was_failed)) = ref_vec.iter_mut().find(|(seen, _)| *seen == frame) {
                if failed && !*was_failed {
                    *was_failed = true;
                    (false, true)
                } else {
                    (false, false)
                }
            } else {
                ref_vec.push((frame, failed));
                (true, failed)
            }
        };

        let recent = 64u32;
        // Exercise in-order, out-of-order, recovered->failed upgrades, duplicates,
        // expiry, and u32::MAX wraparound.
        let base = u32::MAX - 20;
        let events = [
            (base, base, false),
            (base, base + 1, false),
            (base, base + 2, true),
            (base, base + 3, true),
            (base.wrapping_add(10), base.wrapping_add(10), false),
            (base.wrapping_add(5), base.wrapping_add(10), true),
            (base.wrapping_add(5), base.wrapping_add(12), false),
            // Advance past expiry for base (distance >= 64)
            (base.wrapping_add(64), base.wrapping_add(64), false),
            (base.wrapping_add(63), base.wrapping_add(64), true),
            // Same slot mod 1024 with a new frame after expiry
            (base.wrapping_add(1024), base.wrapping_add(1024), false),
            (base.wrapping_add(1024), base.wrapping_add(1024), true),
            (base.wrapping_add(1024), base.wrapping_add(1025), true),
        ];
        for (frame, last_sent, failed) in events {
            assert_eq!(
                fast.record(frame, last_sent, recent, failed),
                ref_record(frame, last_sent, recent, failed),
                "mismatch at frame={frame}, last_sent={last_sent}, failed={failed}"
            );
        }
    }
}
