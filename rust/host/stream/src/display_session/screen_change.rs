//! A foldable's screen changes on its stream's own display (0x555E, design 37).
//!
//! [`ScreenSlot`] belongs to the display and outlives a stream: which two screens the display
//! was made for, the size a change left it at, the requests of the stream that shows it now,
//! and the fence the capture waits at. The display's heartbeat thread carries the changes out
//! ([`butterpollo_media_policy::screen_change::worker`]); [`Changer`] is what that worker does
//! with the display. It holds the display's state only within a step, never while it waits.
use super::Prepared;
use super::apply::applied_mode;
use super::lifecycle::CaptureTarget;
use butterpollo_media_policy::screen_change::desktop::{self, Change};
use butterpollo_media_policy::screen_change::fence::Fence;
use butterpollo_media_policy::screen_change::{Reason, ScreenChanges, Size, worker};
use butterpollo_win_display::display::{self, Guard, ScaleRule, SizeChange};
use butterpollo_win_display::display_arrangement;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

mod admission;
pub(super) use admission::{admitted, free_size};
pub use admission::{launch_offers_screens, offered_screens};

/// How often the display's lease is renewed while a change waits. The driver takes a display
/// away after ten seconds without a word from the host.
const RENEW: Duration = Duration::from_secs(1);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// See the module.
pub(crate) struct ScreenSlot {
    fence: Fence,
    /// Both screens' sizes, when the display is the stream's own and lists them.
    screens: Option<[Size; 2]>,
    /// The size the last change or turn left, in place of the one the display was prepared for.
    size: Mutex<Option<Size>>,
    scale: Mutex<Option<KeptScale>>,
    stream: Mutex<Stream>,
    idle: Condvar,
}

/// A Windows scale the smaller screen could not have.
#[derive(Clone, Copy)]
struct KeptScale {
    /// What the display had before.
    wanted: u32,
    /// What the last change left. Another scale now is the user's choice.
    left: u32,
}

#[derive(Default)]
struct Stream {
    changes: Option<Arc<ScreenChanges>>,
    /// The worker is at it.
    running: bool,
}

impl ScreenSlot {
    pub(super) fn new(screens: Option<[Size; 2]>) -> Self {
        Self {
            fence: Fence::default(),
            screens,
            size: Mutex::new(None),
            scale: Mutex::new(None),
            stream: Mutex::default(),
            idle: Condvar::new(),
        }
    }

    /// Closed while the display changes. The capture worker parks there.
    pub(crate) fn fence(&self) -> &Fence {
        &self.fence
    }

    pub(super) fn screens(&self) -> Option<[Size; 2]> {
        self.screens
    }

    pub(super) fn size(&self) -> Option<Size> {
        *lock(&self.size)
    }

    /// The display `prepared` for that size turned with its stream and shows `shown` now, whose
    /// numbers can differ (a scale, a monitor's own mode). A stream that comes back finds it in
    /// that shape only.
    pub(super) fn turned(&self, prepared: Size, shown: Size) {
        let mut size = lock(&self.size);
        let (width, height) = size.unwrap_or(prepared);
        if width != height && (width > height) != (shown.0 > shown.1) {
            *size = Some((height, width));
        }
    }

    /// The display follows this stream's requests from now on.
    pub(super) fn attach(&self, changes: Arc<ScreenChanges>) {
        let earlier = lock(&self.stream).changes.replace(changes);
        if let Some(earlier) = earlier {
            earlier.close(Reason::OwnershipChanged);
        }
    }

    /// Another stream takes the display over: a change of the earlier one goes back.
    pub(super) fn release(&self) {
        let earlier = lock(&self.stream).changes.clone();
        if let Some(earlier) = earlier {
            earlier.close(Reason::OwnershipChanged);
        }
    }

    /// The stream of `changes` ends. Returns once the display is settled.
    pub(super) fn detach(&self, changes: &Arc<ScreenChanges>) {
        changes.end();
        {
            let mut stream = lock(&self.stream);
            if stream
                .changes
                .as_ref()
                .is_some_and(|held| Arc::ptr_eq(held, changes))
            {
                stream.changes = None;
            }
        }
        self.wait_idle();
    }

    pub(super) fn is_idle(&self) -> bool {
        !lock(&self.stream).running
    }

    /// Waits until no change is under way. Each ends by itself.
    pub(super) fn wait_idle(&self) {
        drop(
            self.idle
                .wait_while(lock(&self.stream), |stream| stream.running)
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    /// Runs the changes that are due, on the display's heartbeat thread. When to look again.
    pub(super) fn run(
        &self,
        act: impl FnOnce(&Arc<ScreenChanges>, &Fence) -> Option<Instant>,
    ) -> Option<Instant> {
        struct Running<'a>(&'a ScreenSlot);
        impl Drop for Running<'_> {
            fn drop(&mut self) {
                lock(&self.0.stream).running = false;
                self.0.idle.notify_all();
            }
        }
        let changes = {
            let mut stream = lock(&self.stream);
            let changes = stream.changes.clone()?;
            stream.running = true;
            changes
        };
        let _running = Running(self);
        act(&changes, &self.fence)
    }
}

/// What the heartbeat thread knows of its display.
pub(super) struct DisplayWorker {
    pub(super) state: Arc<Mutex<Prepared>>,
    pub(super) slot: Arc<ScreenSlot>,
    pub(super) target: CaptureTarget,
    pub(super) active: Arc<AtomicUsize>,
    pub(super) stop: Arc<AtomicBool>,
    pub(super) host: Weak<crate::state::Host>,
}

impl DisplayWorker {
    pub(super) fn run_changes(&self) -> Option<Instant> {
        self.slot.run(|changes, fence| {
            let mut changer = Changer {
                worker: self,
                changes,
                reserved: None,
                renewed: Cell::new(Instant::now()),
            };
            worker::run(changes, fence, &mut changer)
        })
    }
}

/// The display side of one run of the worker.
struct Changer<'a> {
    worker: &'a DisplayWorker,
    changes: &'a ScreenChanges,
    reserved: Option<SizeChange>,
    renewed: Cell<Instant>,
}

impl Changer<'_> {
    /// One stream shows the display, and no other display or window in its place.
    fn alone(&self) -> Result<(), Reason> {
        if self.worker.target.redirected() {
            return Err(Reason::Ineligible);
        }
        if self.worker.active.load(Ordering::Acquire) != 1
            || self.worker.stop.load(Ordering::Acquire)
        {
            return Err(Reason::OwnershipChanged);
        }
        Ok(())
    }

    /// Windows and the game can take a change now.
    fn calm(&self) -> Result<(), Reason> {
        let held = self
            .worker
            .host
            .upgrade()
            .is_some_and(|h| h.curtain.up() || h.quick_suspend.suspended());
        if held || butterpollo_win_io::input::secure_desktop_shown() {
            return Err(Reason::Busy);
        }
        Ok(())
    }

    /// Keeps the driver's lease. The state is busy only for other short work on the display,
    /// so the next pass is early enough.
    fn renew(&self) {
        if self.renewed.get().elapsed() < RENEW {
            return;
        }
        let Ok(mut prepared) = self.worker.state.try_lock() else {
            return;
        };
        self.renewed.set(Instant::now());
        if let Err(error) = prepared.display.as_mut().map_or(Ok(()), Guard::keep_alive) {
            tracing::warn!(error = %format!("{error:#}"), "screen change: the display's lease was not renewed");
        }
    }

    fn reserved(&mut self) -> Result<&mut SizeChange, Reason> {
        self.reserved.as_mut().ok_or(Reason::OwnershipChanged)
    }

    /// Takes the display for one change, unless something else is at work on it.
    fn reserve(&self) -> Result<SizeChange, Reason> {
        let screens = self.worker.slot.screens.ok_or(Reason::Ineligible)?;
        let prepared = lock(&self.worker.state);
        if prepared.machine.recovery.pending
            || prepared
                .machine
                .departure_unsettled(display_arrangement::departures())
        {
            return Err(Reason::Busy);
        }
        let shown = display::output_scale(&prepared.output).ok();
        let kept = *lock(&self.worker.slot.scale);
        let scale = ScaleRule {
            configured: prepared.recovery_scale,
            wanted: kept
                .filter(|kept| Some(kept.left) == shown)
                .map(|kept| kept.wanted),
        };
        prepared
            .display
            .as_ref()
            .ok_or(Reason::Ineligible)?
            .reserve_size(screens, scale)
    }
}

/// What the display's own records say about its scale once a change moved it from `before` to
/// `after`: that is no choice of the user's, and what a later repair puts back.
fn note_scale(prepared: &mut Prepared, kept: &mut Option<KeptScale>, before: u32, after: u32) {
    if before == after {
        return;
    }
    let wanted = kept
        .filter(|kept| kept.left == before)
        .map_or(before, |kept| kept.wanted);
    *kept = Some(KeptScale {
        wanted,
        left: after,
    });
    if prepared.scale_baseline.is_some() {
        prepared.scale_baseline = Some(after);
    }
    if prepared.recovery_scale > 0 {
        prepared.recovery_scale = i64::from(after);
    }
}

impl worker::Display for Changer<'_> {
    fn prepare(&mut self, to: Size) -> Result<desktop::Prepared, Reason> {
        self.alone()?;
        butterpollo_win_io::input::keep_on_input_desktop();
        self.renew();
        self.calm()?;
        let mut reserved = self.reserve()?;
        let prepared = desktop::prepare(&mut reserved, to)?;
        if matches!(prepared, desktop::Prepared::Ready(_)) {
            self.reserved = Some(reserved);
        }
        Ok(prepared)
    }

    fn is_ours(&mut self) -> Result<(), Reason> {
        self.renew();
        self.alone()?;
        if self.reserved()?.asked_to_end() {
            return Err(Reason::OwnershipChanged);
        }
        Ok(())
    }

    fn untouched(&mut self, change: &Change) -> Result<(), Reason> {
        self.calm()?;
        desktop::untouched(self.reserved()?, change)
    }

    fn apply(&mut self, change: &Change) -> Result<(), Reason> {
        desktop::apply(self.reserved()?, change)
    }

    fn restore(&mut self, change: &Change) -> Result<(), Reason> {
        // A prompt may have switched the desktop since.
        butterpollo_win_io::input::keep_on_input_desktop();
        self.renew();
        desktop::restore(self.reserved()?, change)
    }

    fn leave(&mut self, change: &Change, unused: bool) {
        if let Some(mut reserved) = self.reserved.take()
            && unused
        {
            desktop::withdraw(&mut reserved, change);
        }
    }

    fn keep(&mut self, change: &Change) {
        let arranged = {
            let mut prepared = lock(&self.worker.state);
            prepared.recovery_dimensions = change.to;
            *lock(&self.worker.slot.size) = Some(change.to);
            if let (Some(before), Ok(after)) =
                (change.from.scale, display::output_scale(&prepared.output))
            {
                let mut kept = lock(&self.worker.slot.scale);
                note_scale(&mut prepared, &mut kept, before, after);
            }
            if let Some(reserved) = self.reserved.take() {
                reserved.keep(change.to);
            }
            prepared.mode_report.adopt(change.to);
            let applied = applied_mode(&prepared.output);
            prepared.mode_report.publish(applied);
            prepared._arrangement.is_some()
        };
        if arranged && let Err(error) = display_arrangement::display_resized() {
            tracing::warn!(error = %format!("{error:#}"), "screen change: Windows did not save the layout with the new size");
        }
    }

    fn give_up(&mut self, _: &Change) {
        self.reserved = None;
        lock(&self.worker.state)
            .machine
            .begin_recovery(Instant::now());
    }

    fn pause_input(&mut self) {
        self.changes.hold_input(true);
    }

    fn resume_input(&mut self) {
        self.changes.hold_input(false);
    }

    fn waiting(&self) -> bool {
        self.renew();
        self.worker.stop.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests;
