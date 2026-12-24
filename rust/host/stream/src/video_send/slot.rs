//! Shared slot, backlog accounting, and slab recycling between the encode loop,
//! video packetizer thread, and paced transport thread.

use super::*;

pub(super) struct Frame {
    pub(super) encoded: Encoded,
    pub(super) peer: SocketAddr,
    pub(super) claimed: Instant,
    pub(super) polled: Instant,
    pub(super) latency: Duration,
    /// Capture/encode-loop tick that produced this output (Punktfunk's `cap_at`).
    pub(super) processing_started: Instant,
    /// Frames skipped just before this one; their wire numbers stay used.
    pub(super) skipped: u32,
    /// An untapped frame or slice before this frame was discarded; signal a DVR discontinuity
    /// in packetizer order right before tapping this frame.
    pub(super) dvr_discontinuity: bool,
    /// A new picture's claim, for the stage timings.
    pub(super) claim: Option<Claim>,
    /// The encoder's slice delivery when the frame was submitted.
    pub(super) slice_blocks: usize,
}

/// Fully prepared packets. Their Moonlight timing is immutable before the send queue.
pub(super) struct Prepared {
    pub(super) blocks: InlineBlocks<PacketSlab>,
    pub(super) counts: InlineBlocks<usize>,
    pub(super) layout: InlineBlocks<(usize, usize)>,
    pub(super) packetizer: VideoPacketizer,
    pub(super) wire_frame: u32,
    pub(super) idr: bool,
    pub(super) after_invalidation: bool,
    pub(super) frame_cap_bytes: Option<u64>,
    /// The cap the host asked the encoder for (AMF only).
    pub(super) cap_target_bytes: Option<u64>,
    /// AMF encoded this keyframe again in place of an oversize scene cut.
    pub(super) reencoded: bool,
    /// Too large for full FEC within Moonlight's four blocks.
    pub(super) fec_limited: bool,
    pub(super) payload_bytes: usize,
    pub(super) peer: SocketAddr,
    pub(super) claimed: Instant,
    /// The encoder's first unit of the frame was in hand. A whole frame has one.
    pub(super) polled: Instant,
    /// The frame's last unit was in hand: the same as `polled` for a whole frame, and for
    /// a streamed one the part that completes it.
    pub(super) last_polled: Instant,
    /// Blocks of a streamed frame that were built before its last unit arrived.
    pub(super) early_blocks: usize,
    pub(super) packetized: Instant,
    pub(super) prepared: Instant,
    pub(super) latency: u64,
    pub(super) processing: u64,
    pub(super) age: u64,
    pub(super) claim: Option<Claim>,
    /// The RTP timestamp on the wire, for the timing record.
    pub(super) timestamp: u32,
    /// Set when this is one FEC block of a streamed frame, not a whole frame.
    pub(super) stream: Option<Part>,
    /// The encoder returned the frame whole, even when it goes out block by
    /// block; false for a frame the encoder delivered in units.
    pub(super) whole: bool,
    /// On the first part of a whole frame sent block by block: the frame's
    /// wire bytes, which the keyframe recovery estimate counts from the start.
    pub(super) frame_wire_bytes: Option<usize>,
    /// Total planned `(packets, wire_bytes)` for a whole frame or the `first`
    /// part of an early-block whole frame, pre-recorded in `LinkRate` before
    /// block 0 leaves so early-block `0x5502` FEC reports are not dropped.
    pub(super) planned_frame: Option<(usize, usize)>,
}

impl Prepared {
    /// A later block of a whole frame sent block by block: the frame is
    /// already counted, and its keyframe already timed, from its first.
    pub(super) fn continues_whole(&self) -> bool {
        self.whole && self.stream.is_some_and(|part| !part.first)
    }
}

/// Where a block sits in a streamed frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Part {
    pub(super) first: bool,
    pub(super) last: bool,
}

pub(super) struct State {
    pub(super) pending: Option<Frame>,
    pub(super) sending: bool,
    pub(super) sending_keyframe: bool,
    pub(super) ready: Option<Prepared>,
    pub(super) transmitting: bool,
    pub(super) transmitting_frame: Option<u32>,
    pub(super) transmitting_keyframe: bool,
    /// Updated after actual send progress, never a wall-clock-only countdown.
    pub(super) transmitting_remaining: Option<Duration>,
    /// The stream thread's last recovery lead: send progress wakes it only
    /// when the remaining time crosses it.
    pub(super) recovery_lead: Option<Duration>,
    /// Only a timed keep-awake wait needs the Win32 event. All transitions
    /// and notifications are serialized by the slot's state mutex.
    pub(super) timed_wait: bool,
    /// A streamed frame is open on the packetizer thread: some of its blocks
    /// may be out and the encoder still produces the rest. It counts toward
    /// the claim backlog only, so a new picture is not claimed (and aged)
    /// behind it, while recreation still waits just for what is queued.
    pub(super) streaming: bool,
    /// A whole frame goes to the paced sender block by block: it counts once,
    /// though it is being packetized and sent at the same time.
    pub(super) whole_open: bool,
    pub(super) whole_open_frame: Option<u32>,
    pub(super) next_wire_frame: u32,
    pub(super) skipped: u32,
    pub(super) dvr_discontinuity: bool,
    pub(super) wake_idle: bool,
    pub(super) error: Option<String>,
}

impl State {
    /// A client waiting for a keyframe throws away the frames before it.
    /// The skipped frame keeps its wire number, so the encoder's frame
    /// numbers (reference frame invalidation) still match the wire.
    /// A streamed frame's units and blocks are not skipped: the frame is
    /// already half on the wire, and dropping a piece of it would leave a
    /// frame the client cannot finish and an index nobody consumed.
    /// Detached slabs go back to the slot pool after releasing the state lock.
    pub(super) fn skip_pending(&mut self, slab_spills: &mut Vec<InlineBlocks<PacketSlab>>) -> bool {
        let raw = self
            .pending
            .as_ref()
            .is_some_and(|frame| !frame.encoded.idr && frame.encoded.unit == Unit::Whole);
        if raw {
            self.pending = None;
            self.skipped = self.skipped.wrapping_add(1);
            self.dvr_discontinuity = true;
        }
        let prepared = self
            .ready
            .as_ref()
            .is_some_and(|frame| !frame.idr && frame.stream.is_none());
        if prepared {
            // Packetization has already spent this frame's numbers and IVs.
            let frame = self.ready.take().unwrap();
            slab_spills.push(frame.blocks);
        }
        raw || prepared
    }

    pub(super) fn try_open_whole(&mut self, wire_frame: u32) -> bool {
        self.whole_open = self.ready.is_none();
        self.whole_open_frame = self.whole_open.then_some(wire_frame);
        self.whole_open
    }

    pub(super) fn backlog(&self) -> Result<usize> {
        if let Some(error) = &self.error {
            bail!("video sender stopped: {error}");
        }
        let frame = if self.whole_open {
            1 + usize::from(
                self.transmitting
                    && self
                        .transmitting_frame
                        .zip(self.whole_open_frame)
                        .is_some_and(|(tx, open)| tx != open),
            )
        } else {
            usize::from(self.sending)
                + usize::from(self.transmitting)
                + usize::from(
                    self.ready
                        .as_ref()
                        .is_some_and(|f| !(self.transmitting && f.continues_whole())),
                )
        };
        Ok(frame + usize::from(self.pending.is_some()))
    }

    pub(super) fn claim_backlog(&self, recovery_lead: Option<Duration>) -> Result<usize> {
        Ok(self.backlog()?
            + usize::from(
                self.streaming
                    || self.sending_keyframe
                    || (self.transmitting_keyframe
                        && !self
                            .transmitting_remaining
                            .zip(recovery_lead)
                            .is_some_and(|(remaining, lead)| remaining <= lead))
                    || self.pending.as_ref().is_some_and(|f| f.encoded.idr)
                    || self
                        .ready
                        .as_ref()
                        .is_some_and(|f| f.idr && !f.continues_whole()),
            ))
    }
}

pub(super) const NO_RECOVERY_LEAD: u64 = u64::MAX;

pub(super) fn encode_recovery_lead(lead: Option<Duration>) -> u64 {
    match lead {
        Some(duration) => duration.as_nanos().min(u128::from(u64::MAX - 1)) as u64,
        None => NO_RECOVERY_LEAD,
    }
}

pub(super) fn lead_open(remaining: Option<Duration>, lead_nanos: u64) -> bool {
    lead_nanos != NO_RECOVERY_LEAD
        && remaining.is_some_and(|remaining| remaining.as_nanos() <= u128::from(lead_nanos))
}

pub(super) struct Slot {
    pub(super) state: Mutex<State>,
    /// Lock-free mirror of `state.recovery_lead` in nanoseconds
    /// ([`NO_RECOVERY_LEAD`] when unset) so per-batch IDR progress checks skip
    /// `state.lock()` unless the open/closed state actually changes.
    pub(super) recovery_lead_nanos: AtomicU64,
    /// Whole frames, streamed slices and early blocks share the same slabs.
    /// A separate lock keeps trimming and freeing slabs outside the
    /// sender `state` mutex.
    pub(super) slabs: SlabPool,
    /// Only the packetizer waits for new work. Completing a send or
    /// advancing a recovery frame must not wake it with an empty slot.
    pub(super) pending_changed: Condvar,
    /// The stream thread waits for room or for the backlog to drain.
    pub(super) changed: Condvar,
    /// The prepared slot: the paced sender waits here for a frame, the
    /// packetizer for room.
    pub(super) ready_changed: Condvar,
    /// Wakes a timed idle keep-awake wait the instant a new frame or toggle arrives.
    pub(super) ready_signal: Signal,
    pub(super) stop: AtomicBool,
    /// Set with `stop`, so the paced sender's timer wait ends at once instead
    /// of sleeping out its pace after a stop (the PyroWave sender's signal).
    pub(super) stop_signal: Signal,
    pub(super) stream_id: String,
}

/// Panic-safe RAII guard ensuring `video-packetize` and `video-send` threads
/// always call [`Slot::finish`] and wake all blocked waiters even if they unwind.
pub(super) struct FinishOnDrop<'a> {
    slot: Option<&'a Slot>,
    thread: &'static str,
}

impl<'a> FinishOnDrop<'a> {
    pub(super) fn new(slot: &'a Slot, thread: &'static str) -> Self {
        Self {
            slot: Some(slot),
            thread,
        }
    }

    pub(super) fn finish(&mut self, result: Result<()>) {
        if let Some(slot) = self.slot.take() {
            slot.finish(result);
        }
    }
}

impl Drop for FinishOnDrop<'_> {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take() {
            slot.finish(Err(anyhow::anyhow!(
                "{} thread panicked unexpectedly",
                self.thread
            )));
        }
    }
}

impl Slot {
    pub(super) fn set_recovery_lead(&self, state: &mut State, lead: Option<Duration>) {
        state.recovery_lead = lead;
        self.recovery_lead_nanos
            .store(encode_recovery_lead(lead), Ordering::Release);
    }

    /// Takes a contiguous slab from the pool, or an empty one that allocates on use.
    pub(super) fn take_slab(&self) -> PacketSlab {
        self.slabs.take()
    }

    /// Returns contiguous slabs to the pool for the next frame to fill again.
    /// Callers must not hold the sender state mutex across this.
    pub(super) fn recycle_slabs(&self, slabs: impl IntoIterator<Item = PacketSlab>) {
        for slab in slabs {
            self.slabs.give(slab);
        }
    }

    pub(super) fn finish(&self, result: Result<()>) {
        let (pending, ready) = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Err(error) = result {
                state.error.get_or_insert_with(|| format!("{error:#}"));
            }
            self.stop.store(true, Ordering::Release);
            let _ = self.stop_signal.set();
            self.signal_timed_wait(&state);
            let pending = state.pending.take();
            let ready = state.ready.take();
            state.sending = false;
            state.sending_keyframe = false;
            state.streaming = false;
            state.whole_open = false;
            state.whole_open_frame = None;
            state.transmitting = false;
            state.transmitting_frame = None;
            state.transmitting_keyframe = false;
            state.transmitting_remaining = None;
            state.dvr_discontinuity = false;
            self.pending_changed.notify_one();
            self.changed.notify_all();
            self.ready_changed.notify_all();
            (pending, ready)
        };
        drop(pending);
        if let Some(frame) = ready {
            self.recycle_slabs(frame.blocks);
        }
    }

    /// The condvar handles parked waits. Keep the event check under the
    /// same mutex as the reset and arm in `transmit_with_idle`.
    fn signal_timed_wait(&self, state: &State) {
        if state.timed_wait {
            let _ = self.ready_signal.set();
        }
    }

    pub(super) fn enqueue(&self, frame: Prepared) -> Result<()> {
        let mut state = self.state.lock().unwrap();
        while state.ready.is_some() && !self.stop.load(Ordering::Acquire) {
            state = self.ready_changed.wait(state).unwrap();
        }
        state.backlog()?;
        if !self.stop.load(Ordering::Acquire) {
            // The backlog does not shrink: the frame was counted as being sent.
            state.ready = Some(frame);
            self.signal_timed_wait(&state);
            self.ready_changed.notify_one();
        }
        Ok(())
    }

    pub(super) fn run(&self, mut send: impl FnMut(Frame) -> Result<u32>) -> Result<()> {
        loop {
            let frame = {
                let mut state = self.state.lock().unwrap();
                while state.pending.is_none() && !self.stop.load(Ordering::Acquire) {
                    state = self.pending_changed.wait(state).unwrap();
                }
                if self.stop.load(Ordering::Acquire) {
                    return Ok(());
                }
                state.sending = true;
                let mut frame = state.pending.take().unwrap();
                state.sending_keyframe = frame.encoded.idr;
                frame.skipped = std::mem::take(&mut state.skipped);
                frame.dvr_discontinuity |= std::mem::take(&mut state.dvr_discontinuity);
                self.changed.notify_all();
                frame
            };
            let next_wire_frame = send(frame)?;
            let mut state = self.state.lock().unwrap();
            state.next_wire_frame = next_wire_frame;
            state.sending = false;
            state.sending_keyframe = false;
            // With `sending`: the frame's blocks are all queued or out, and it
            // still counts once.
            state.whole_open = false;
            state.whole_open_frame = None;
            self.changed.notify_all();
        }
    }

    /// The packetizer gave up a whole frame part way through its blocks. A
    /// frame given up while the sender waits for its next block is no longer
    /// a keyframe in flight; one whose block is being sent ends with it.
    pub(super) fn abandon_whole(&self) {
        let mut state = self.state.lock().unwrap();
        state.whole_open = false;
        state.whole_open_frame = None;
        if !state.transmitting && state.ready.is_none() {
            state.transmitting_keyframe = false;
            state.transmitting_remaining = None;
        }
        self.changed.notify_all();
    }

    pub(super) fn wake_transport(&self) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.wake_idle = true;
        self.signal_timed_wait(&state);
        self.ready_changed.notify_one();
    }

    pub(super) fn stop(&self) {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.stop.store(true, Ordering::Release);
        let _ = self.stop_signal.set();
        self.signal_timed_wait(&state);
        self.pending_changed.notify_one();
        self.changed.notify_all();
        self.ready_changed.notify_all();
    }

    /// A frame was skipped from the pending or the prepared slot: room for
    /// the stream thread, and for a packetizer waiting to hand over.
    pub(super) fn skipped(&self) {
        self.changed.notify_all();
        self.ready_changed.notify_one();
    }
}
