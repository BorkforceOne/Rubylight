//! Driver-loss tracking, bounded reopen scheduling and PnP recovery wiring for
//! [`super::GamepadThread`].

use super::*;

/// The driver's refusals of the pads' handle since pads last worked for
/// LOST_SPAN, and failed opens among them (#138).
#[derive(Default)]
pub(super) struct Losses {
    pub(super) count: usize,
    pub(super) open_failures: usize,
    pub(super) opened: Option<Instant>,
    pub(super) warned: bool,
    pub(super) recovering: bool,
    pub(super) memory: Option<PadMemory>,
}

impl Losses {
    pub(super) fn opened(&mut self, now: Instant) {
        self.opened = Some(now);
    }

    /// Whether the pads now open have worked for LOST_SPAN.
    pub(super) fn worked(&self, now: Instant) -> bool {
        self.opened
            .is_some_and(|at| now.saturating_duration_since(at) >= LOST_SPAN)
    }

    /// Records a refusal at `now`. Returns how long to wait before opening
    /// the driver again along the graduated backoff cadence (`2s -> 5s -> 15s -> 60s`).
    pub(super) fn record(&mut self, now: Instant, poll: &Polling) -> Duration {
        if self.worked(now) {
            self.count = 0;
        }
        self.opened = None;
        self.open_failures = 0;
        self.count += 1;
        self.warned |= self.count >= LOST_LIMIT;
        poll.backoff_for(self.count - 1)
    }

    /// Records a failed driver open. Polls fast at `poll.reopen` while PnP recovery
    /// is active; otherwise advances the graduated `2s -> 5s -> 15s -> 60s` backoff.
    pub(super) fn record_open_failure(&mut self, poll: &Polling) -> Duration {
        if self.recovering {
            return poll.reopen;
        }
        let wait = poll.backoff_for(self.open_failures);
        self.open_failures = self.open_failures.saturating_add(1);
        wait
    }

    /// Resets retry/backoff state on a fresh controller arrival (e.g. AFK reconnect),
    /// preserving carried pad memory. Returns whether the driver-lost warning was up.
    pub(super) fn reset_on_arrival(&mut self) -> bool {
        self.count = 0;
        self.open_failures = 0;
        std::mem::take(&mut self.warned)
    }

    /// Whether the driver is opened again only at input, and seldom, until
    /// a controller arrives again or the next stream starts.
    pub(super) fn stopped(&self) -> bool {
        self.count >= STOP_LIMIT
    }

    /// Whether the warning should go: true once, when pads opened after it
    /// worked for LOST_SPAN.
    pub(super) fn recovered(&mut self, now: Instant) -> bool {
        if !self.warned || !self.worked(now) {
            return false;
        }
        self.warned = false;
        self.count = 0;
        true
    }
}

/// The console warning for a driver that keeps refusing the pads' handle,
/// with how many more times it is opened again.
pub(super) fn lost_warning<D: Driver>(
    present: bool,
    left: usize,
    retry: Duration,
    slow: Duration,
) -> String {
    let gone = if present {
        ""
    } else {
        ", and its device is gone"
    };
    let slow = slow.as_secs();
    let next = match left {
        0 => format!(
            "Rubylight now opens it again only when a controller is used, at most once every {slow} seconds, until a controller reconnects or the next stream or game launch starts; controllers may not work meanwhile, while keyboard and mouse remain available"
        ),
        left => format!(
            "Rubylight opens it again up to {left} more time{}, at least {} seconds apart, then only when a controller is used, at most once every {slow} seconds, until a controller reconnects or the next stream or game launch starts; meanwhile controllers may not respond, while keyboard and mouse remain available",
            if left == 1 { "" } else { "s" },
            retry.as_secs()
        ),
    };
    D::refusal(gone, &next)
}

/// Counts a refusal and sets when the driver is opened again; the console
/// warns from the LOST_LIMIT'th.
pub(super) fn count_refusal<D: Driver>(
    shared: &Shared<D>,
    losses: &mut Losses,
    retry: &mut Option<Instant>,
    present: bool,
    poll: &Polling,
) -> Duration {
    let now = Instant::now();
    let wait = losses.record(now, poll);
    *retry = Some(now + wait);
    if losses.warned {
        shared.warnings.lock().unwrap().set(
            DRIVER_LOST,
            lost_warning::<D>(
                present,
                STOP_LIMIT.saturating_sub(losses.count),
                wait,
                poll.slow_retry(),
            ),
        );
    }
    wait
}

/// Closes pads whose driver refused their handle and schedules reopen (#138).
pub(super) fn forget_lost<D: Driver, P: Pads<D::Source>>(
    shared: &Shared<D>,
    pads: &mut Option<P>,
    losses: &mut Losses,
    retry: &mut Option<Instant>,
    poll: &Polling,
) -> bool {
    if !pads.as_ref().is_some_and(P::lost) {
        return false;
    }
    let present = pads.as_ref().is_some_and(P::driver_present);
    losses.memory = pads.as_ref().map(P::memory);
    // Drop every handle to `Rubylight Virtual Gamepad` (gamepad plus sibling VHF
    // keyboard/mouse/touchpad endpoints) before PnP recovery so no stale handle
    // wedges the devnode teardown/restart (#138, #310).
    *pads = None;
    D::drop_dead_handles();
    shared.prepared_vhf_xbox.store(0, Ordering::Release);
    shared.audio_ready.store(0, Ordering::Release);
    if !present {
        losses.recovering = P::recover_driver();
    }
    let wait = count_refusal(shared, losses, retry, present, poll);
    let reopen_in = if losses.recovering && wait > poll.reopen {
        *retry = Some(Instant::now() + poll.reopen);
        poll.reopen
    } else {
        wait
    };
    tracing::warn!(
        device = if present { "present" } else { "gone" },
        refusals = losses.count,
        reopen_in = ?reopen_in,
        "the virtual gamepad driver refused the host's handle{}: its controllers are closed and the driver will be opened again{}",
        D::REFUSAL_CODES,
        if losses.stopped() {
            " at input only, until a controller reconnects or the next stream or game launch starts"
        } else {
            ""
        }
    );
    true
}

// Only one open failure applies, even when the cause changes between retries.
fn open_warning(warnings: &Warnings, current: Option<(&str, String)>) {
    for code in [
        "input_gamepad",
        "input_gamepad_admin",
        "input_gamepad_repair",
    ] {
        if current.as_ref().is_none_or(|(now, _)| *now != code) {
            warnings.clear(code);
        }
    }
    if let Some((code, message)) = current {
        warnings.set(code, message);
    }
}

/// Opens the driver, retrying faster while bounded PnP recovery is active.
pub(super) fn open_driver<D: Driver, P: Pads<D::Source>>(
    shared: &Shared<D>,
    open: &mut impl FnMut() -> Result<P>,
    losses: &mut Losses,
    retry: &mut Option<Instant>,
    poll: &Polling,
) -> Option<P> {
    let now = Instant::now();
    match open() {
        Ok(mut opened) => {
            open_warning(&shared.warnings.lock().unwrap(), None);
            shared.refused.store(false, Ordering::Release);
            losses.recovering = false;
            losses.open_failures = 0;
            losses.opened(now);
            if let Some(memory) = losses.memory.take() {
                opened.remember(memory);
            }
            Some(opened)
        }
        Err(error) => {
            losses.recovering = P::recovering_driver();
            let warning = D::open_warning(&error);
            open_warning(&shared.warnings.lock().unwrap(), Some(warning));
            if P::refused_for_good(&error) {
                shared.refused.store(true, Ordering::Release);
                // A launch about to wait holds the queue: it sees this, or is woken.
                drop(shared.queue.lock());
                shared.wake.notify_all();
            }
            let wait = losses.record_open_failure(poll);
            *retry = Some(now + wait);
            None
        }
    }
}

/// Next timer-driven reopen while a controller waits to arrive again.
pub(super) fn reopen_at(
    open: bool,
    retry: Option<Instant>,
    setup: &[Event],
    losses: &Losses,
) -> Option<Instant> {
    if open
        || (losses.count == 0 && !losses.recovering)
        || losses.stopped()
        || !setup
            .iter()
            .any(|kept| matches!(kept, Event::Arrival { .. }))
    {
        return None;
    }
    retry
}

#[test]
fn gamepad_open_warning_tracks_the_latest_cause_and_clears_on_success() {
    let warnings = Warnings::default();
    for code in [
        "input_gamepad_admin",
        "input_gamepad_repair",
        "input_gamepad",
    ] {
        open_warning(&warnings, Some((code, "details".into())));
        let shown = warnings.snapshot();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].code, code);
    }
    open_warning(&warnings, None);
    assert!(warnings.snapshot().is_empty());
}
