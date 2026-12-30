//! Lease and retirement decisions, with WindowServer and the clock supplied by the platform.

mod handoff;

use super::{Size, VirtualOptions, platform::MAX_PIXELS};
use crate::{
    cg::OnlineDisplay,
    display::{Timing, timing_matches_exact},
};
use anyhow::{Context, Result, ensure};
pub(super) use butterpollo_media_policy::display_policy::virtual_identity as identity;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

pub(crate) const VENDOR: u32 = 0x5254;
pub(super) const POLL: Duration = Duration::from_millis(20);
const APPEAR: Duration = Duration::from_millis(1500);
/// From applying a mode to seeing it.
const CHANGE: Duration = Duration::from_millis(2000);
/// How long another mode may show before the right one is picked. Most come up within 60 ms.
const OTHER_MODE: Duration = Duration::from_millis(200);
const DISAPPEAR: Duration = Duration::from_millis(1500);
const RETIRE_HOLD: Duration = Duration::from_secs(10);
const SERIALS: u32 = 8;

pub(in crate::display) trait Platform {
    type Display;
    type Hold;

    fn hold(&self) -> Result<Self::Hold>;
    fn awake(&self) -> Result<bool>;
    fn can_relaunch(&self) -> bool;
    fn online(&self) -> Result<Vec<OnlineDisplay>>;
    fn create(&self, serial: u32) -> Result<(u32, Self::Display)>;
    fn apply(&self, display: &Self::Display, mode: Timing) -> Result<()>;
    /// Has macOS switch a display that is on to a mode that was applied to it.
    fn pick(&self, id: u32, mode: Timing, until: Instant) -> Result<()>;
    fn visible(&self, id: u32) -> bool;
    fn shown(&self, id: u32) -> Option<Timing>;
    fn release(&self, display: Self::Display);

    fn now(&self) -> Instant {
        Instant::now()
    }
    fn pause(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

pub(in crate::display) type Identity = [u8; 16];

pub(super) fn device_id(identity: Identity) -> String {
    format!("cg:rubylight:{:032x}", u128::from_be_bytes(identity))
}

#[derive(Clone, Copy, Debug)]
pub(in crate::display) struct View {
    pub id: u32,
    pub serial: u32,
    pub mode: Timing,
    pub generation: u64,
    pub screens: Option<[Size; 2]>,
    pub users: usize,
    pub resizing: bool,
}

struct Native<P: Platform> {
    display: P::Display,
    hold: P::Hold,
    serial: u32,
    id: u32,
}

struct Live<P: Platform> {
    native: Native<P>,
    view: View,
    client: Option<Identity>,
}

struct Retiring<P: Platform> {
    identity: Identity,
    id: u32,
    serial: u32,
    phase: Retirement<P>,
}

enum Retirement<P: Platform> {
    Deferred {
        display: P::Display,
        hold: Option<P::Hold>,
        until: Instant,
    },
    Removing {
        _hold: P::Hold,
        until: Instant,
    },
    TimedOut,
}

pub(in crate::display) struct Owner<P: Platform> {
    platform: P,
    live: BTreeMap<Identity, Live<P>>,
    idle: Option<handoff::Idle<P>>,
    retiring: Vec<Retiring<P>>,
    stopping: bool,
}

/// The mode macOS shows for `mode`. A virtual display only has whole refresh rates, while a device
/// also asks for the one its screen measures (119.988) or for 59.94. The stream keeps that rate.
fn offered((w, h, mhz): Timing) -> Timing {
    let whole = mhz.saturating_add(500) / 1000 * 1000;
    (w, h, if mhz == 0 { 0 } else { whole.max(1000) })
}

fn valid_mode((w, h, mhz): Timing) -> bool {
    (1..=MAX_PIXELS).contains(&w) && (1..=MAX_PIXELS).contains(&h) && mhz != 0
}

impl<P: Platform> Owner<P> {
    pub fn new(platform: P) -> Self {
        Self {
            platform,
            live: BTreeMap::new(),
            idle: None,
            retiring: Vec::new(),
            stopping: false,
        }
    }

    pub fn view(&self) -> BTreeMap<Identity, View> {
        self.live
            .iter()
            .map(|(&key, value)| (key, value.view))
            .collect()
    }

    fn lease(&self, key: Identity) -> Result<&Live<P>> {
        self.live.get(&key).context("the virtual display is gone")
    }

    fn lease_mut(&mut self, key: Identity) -> Result<&mut Live<P>> {
        self.live
            .get_mut(&key)
            .context("the virtual display is gone")
    }

    fn serial(&self, identity: Identity) -> Result<u32> {
        let online = self.platform.online()?;
        serial_pool(identity)
            .find(|&serial| {
                !online
                    .iter()
                    .any(|d| d.vendor == VENDOR && d.serial == serial)
                    && !self.live.values().any(|d| d.native.serial == serial)
                    && !self.retiring.iter().any(|d| d.serial == serial)
            })
            .context("all Rubylight virtual display serials are still in use")
    }

    fn wait(&self, budget: Duration, mut ready: impl FnMut() -> Result<bool>) -> Result<bool> {
        let until = self.platform.now() + budget;
        loop {
            if ready()? {
                return Ok(true);
            }
            let left = until.saturating_duration_since(self.platform.now());
            if left.is_zero() {
                return Ok(false);
            }
            self.platform.pause(left.min(POLL));
        }
    }

    fn shows(&self, id: u32, timing: Timing) -> bool {
        self.platform
            .shown(id)
            .is_some_and(|shown| timing_matches_exact(timing, shown))
    }

    /// Applies `mode` and waits until the display shows it.
    fn put(&self, native: &Native<P>, mode: Timing) -> Result<()> {
        self.platform.apply(&native.display, mode)?;
        self.await_mode(native, mode, self.platform.now() + CHANGE)
    }

    fn await_mode(&self, native: &Native<P>, mode: Timing, until: Instant) -> Result<()> {
        let left = || until.saturating_duration_since(self.platform.now());
        let shows = || Ok(self.shows(native.id, mode));
        if self.wait(OTHER_MODE.min(left()), shows)? {
            return Ok(());
        }
        let on = self.wait(left(), || Ok(self.platform.shown(native.id).is_some()))?;
        if on
            && !left().is_zero()
            && !shows()?
            // Nothing here may wake a sleeping screen.
            && self.platform.awake()?
            && let Err(error) = self.platform.pick(native.id, mode, until)
        {
            tracing::warn!(
                error = format!("{error:#}"),
                "macOS could not be asked for the virtual display's mode"
            );
        }
        ensure!(
            self.wait(left(), shows)?,
            "macOS did not show the virtual display at {mode:?}, but at {:?}",
            self.platform.shown(native.id)
        );
        Ok(())
    }

    fn create_native(&mut self, key: Identity, mode: Timing) -> Result<Native<P>> {
        let hold = self.platform.hold()?;
        ensure!(
            self.wait(APPEAR, || self.platform.awake())?,
            "the screen output is asleep"
        );
        let serial = self.serial(key)?;
        let (id, display) = self.platform.create(serial)?;
        let native = Native {
            id,
            display,
            serial,
            hold,
        };
        let applied = (|| {
            ensure!(id != 0, "macOS returned no id for the virtual display");
            self.put(&native, mode)?;
            ensure!(
                self.wait(APPEAR, || Ok(self.platform.visible(id)))?,
                "the virtual display did not come on"
            );
            Ok(())
        })();
        if let Err(error) = applied {
            self.retire(key, native);
            return Err(error);
        }
        Ok(native)
    }

    pub fn acquire(
        &mut self,
        key: Identity,
        mode: Timing,
        options: &VirtualOptions,
    ) -> Result<(View, bool)> {
        ensure!(!self.stopping, "virtual displays are shutting down");
        let mode = offered(mode);
        ensure!(valid_mode(mode), "invalid virtual display mode");
        let client = options
            .relaunch_client
            .as_deref()
            .filter(|id| !id.is_empty() && !options.joins && options.screens.is_none())
            .map(identity);
        if let Some((view, owner)) = self.live.get(&key).map(|live| (live.view, live.client)) {
            ensure!(!view.resizing, "the virtual display is changing size");
            if !options.joins {
                let now = view.mode;
                ensure!(
                    (now.0, now.1) == (mode.0, mode.1),
                    "another stream uses this virtual display at {}x{}",
                    now.0,
                    now.1
                );
                // The device quit and started again before its last stream let go of the display.
                // It is this stream's alone, as if that had been in time.
                let takes_over = client.is_some() && client == owner && view.users == 1;
                if (mode.2 > now.2 || takes_over && mode.2 != now.2)
                    && let Err(error) = self.change(key, mode)
                {
                    tracing::warn!(%error, "the shared virtual display keeps its refresh");
                }
                if takes_over {
                    let live = self.lease_mut(key)?;
                    live.view.users += 1;
                    tracing::info!("took over the previous stream's virtual display");
                    return Ok((live.view, false));
                }
            }
            let live = self.lease_mut(key)?;
            live.client = None;
            live.view.users += 1;
            return Ok((live.view, true));
        }
        if let Some(view) = self.reclaim(key, client, mode) {
            return Ok((view, false));
        }
        let until = self.platform.now() + DISAPPEAR;
        loop {
            self.maintain();
            // One that macOS did not remove in time keeps its serial; the next takes another.
            if !self.retiring.iter().any(|display| {
                display.identity == key && !matches!(display.phase, Retirement::TimedOut)
            }) {
                break;
            }
            ensure!(
                self.platform.now() < until && self.platform.awake()?,
                "the previous virtual display is still being removed"
            );
            self.platform.pause(POLL);
        }
        let native = self.create_native(key, mode)?;
        let view = View {
            id: native.id,
            serial: native.serial,
            mode,
            generation: 0,
            screens: options.screens,
            users: 1,
            resizing: false,
        };
        self.live.insert(
            key,
            Live {
                native,
                view,
                client,
            },
        );
        Ok((view, false))
    }

    pub fn change(&mut self, key: Identity, mode: Timing) -> Result<View> {
        let mode = offered(mode);
        ensure!(valid_mode(mode), "invalid virtual display mode");
        let live = self.lease(key)?;
        let before = live.view;
        if before.mode == mode && self.shows(before.id, mode) {
            return Ok(before);
        }
        if let Err(error) = self.put(&live.native, mode) {
            if let Err(error) = self.put(&live.native, before.mode) {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "macOS could not restore the virtual display mode"
                );
            }
            return Err(error);
        }
        let live = self.lease_mut(key)?;
        live.view.mode = mode;
        Ok(live.view)
    }

    pub fn set_mode(&mut self, key: Identity, mode: Timing) -> Result<()> {
        let view = self.lease(key)?.view;
        ensure!(
            view.users == 1 && !view.resizing,
            "another stream or mode change uses this virtual display"
        );
        self.change(key, mode)?;
        Ok(())
    }

    pub fn rate(&mut self, key: Identity, mhz: u32, lower: bool) -> Result<u32> {
        let view = self.lease(key)?.view;
        let (w, h, now) = view.mode;
        let mhz = offered((w, h, mhz)).2;
        if view.resizing || mhz == now || mhz < now && (!lower || view.users > 1) {
            return Ok(now);
        }
        Ok(self.change(key, (w, h, mhz))?.mode.2)
    }

    pub fn reshape(&mut self, key: Identity, size: Size, reserved: bool) -> Result<()> {
        let view = self.lease(key)?.view;
        ensure!(view.users == 1, "another stream uses this virtual display");
        ensure!(
            view.resizing == reserved,
            "another change owns this virtual display"
        );
        if reserved {
            ensure!(
                view.screens.is_some_and(|sizes| sizes.contains(&size)),
                "the virtual display does not offer this size"
            );
        }
        self.change(key, (size.0, size.1, view.mode.2))?;
        Ok(())
    }

    pub fn reserve(&mut self, key: Identity, sizes: [Size; 2]) -> Result<bool> {
        let view = &mut self.lease_mut(key)?.view;
        if view.users != 1 || view.resizing || !lists(*view, sizes) {
            return Ok(false);
        }
        view.resizing = true;
        Ok(true)
    }

    pub fn unreserve(&mut self, key: Identity) {
        if let Some(live) = self.live.get_mut(&key) {
            live.view.resizing = false;
        }
    }

    pub fn repair_mode(&mut self, key: Identity) -> Result<()> {
        let view = self.lease(key)?.view;
        if !view.resizing {
            self.change(key, view.mode)?;
        }
        Ok(())
    }

    pub fn feed(&mut self, key: Identity) -> Result<View> {
        let view = self.lease(key)?.view;
        if view.resizing
            || self
                .platform
                .online()?
                .iter()
                .any(|d| d.id == view.id && d.vendor == VENDOR && d.serial == view.serial)
            || !self.platform.awake()?
        {
            return Ok(view);
        }
        let replacement = self.create_native(key, view.mode)?;
        let live = self.lease_mut(key)?;
        let old = std::mem::replace(&mut live.native, replacement);
        live.view.id = live.native.id;
        live.view.serial = live.native.serial;
        live.view.generation = live.view.generation.wrapping_add(1);
        let new_view = live.view;
        self.retire(key, old);
        Ok(new_view)
    }

    fn retire(&mut self, key: Identity, native: Native<P>) {
        self.retiring.push(Retiring {
            identity: key,
            id: native.id,
            serial: native.serial,
            phase: Retirement::Deferred {
                display: native.display,
                hold: Some(native.hold),
                until: self.platform.now() + RETIRE_HOLD,
            },
        });
        self.maintain();
    }

    pub fn release(&mut self, key: Identity) {
        if let Some(live) = self.live.get_mut(&key) {
            live.view.users -= 1;
            if live.view.users == 0
                && let Some(live) = self.live.remove(&key)
            {
                if let Some(client) = live.client
                    && !live.view.resizing
                    && self.live.is_empty()
                    && self.platform.can_relaunch()
                {
                    self.idle = Some(handoff::Idle::new(key, client, live, self.platform.now()));
                } else {
                    self.retire(key, live.native);
                }
            }
        }
    }

    pub fn stop(&mut self) {
        self.stopping = true;
        for (key, live) in std::mem::take(&mut self.live) {
            self.retiring.push(Retiring {
                identity: key,
                id: live.view.id,
                serial: live.native.serial,
                phase: Retirement::Deferred {
                    display: live.native.display,
                    hold: Some(live.native.hold),
                    until: self.platform.now() + RETIRE_HOLD,
                },
            });
        }
        self.maintain();
    }

    pub fn maintain(&mut self) {
        self.expire_idle();
        if self.retiring.is_empty() {
            return;
        }
        let awake = self.platform.awake();
        let online = self.platform.online().ok();
        self.retiring.retain_mut(|retiring| {
            let gone = online.as_ref().is_some_and(|list| {
                !list.iter().any(|d| {
                    d.id == retiring.id && d.vendor == VENDOR && d.serial == retiring.serial
                })
            });
            let now = self.platform.now();
            match &mut retiring.phase {
                Retirement::Deferred { .. } if gone => false,
                Retirement::Deferred { hold, until, .. } => {
                    // Unknown is not permission to remove a sleeping display.
                    // Keep the object until wake, but do not prevent sleep indefinitely.
                    if now >= *until && hold.take().is_some() {
                        tracing::warn!(
                            display_id = retiring.id,
                            ?awake,
                            "still waiting to remove a virtual display"
                        );
                    }
                    if !matches!(awake, Ok(true)) {
                        return true;
                    }
                    let Some(hold) = hold.take().or_else(|| self.platform.hold().ok()) else {
                        return true;
                    };
                    let phase = std::mem::replace(
                        &mut retiring.phase,
                        Retirement::Removing {
                            _hold: hold,
                            until: now + DISAPPEAR,
                        },
                    );
                    if let Retirement::Deferred { display, .. } = phase {
                        self.platform.release(display);
                    }
                    // Observe the online list again after releasing before we drop the hold.
                    true
                }
                Retirement::Removing { .. } if gone => false,
                Retirement::Removing { until, .. } if now >= *until => {
                    tracing::warn!(
                        display_id = retiring.id,
                        "macOS has not removed the virtual display yet"
                    );
                    retiring.phase = Retirement::TimedOut;
                    true
                }
                Retirement::Removing { .. } => true,
                Retirement::TimedOut => !gone,
            }
        });
    }

    pub fn settled(&self) -> bool {
        self.idle.is_none() && self.retiring.is_empty()
    }

    pub fn stopped(&self) -> bool {
        self.stopping && self.settled()
    }

    pub fn wait_interval(&self) -> Duration {
        if self.idle.is_some()
            || self
                .retiring
                .iter()
                .any(|d| matches!(d.phase, Retirement::Removing { .. }))
        {
            POLL
        } else {
            Duration::from_millis(250)
        }
    }
}

pub(super) fn lists(view: View, sizes: [Size; 2]) -> bool {
    sizes[0] != sizes[1]
        && view
            .screens
            .is_some_and(|listed| sizes.iter().all(|size| listed.contains(size)))
        && sizes.iter().all(|&(w, h)| valid_mode((w, h, view.mode.2)))
}

/// Reuse the same EDID identity on a clean restart, with room to skip a deferred unplug.
fn serial_pool(key: Identity) -> impl Iterator<Item = u32> {
    let hash = key.iter().fold(0x811c9dc5_u32, |hash, &byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x01000193)
    });
    let base = (hash & 0x7fff_ffff) & !(SERIALS - 1);
    (0..SERIALS)
        .map(move |offset| base + offset + 1)
        .filter(|&serial| serial != 0x01010101)
}

#[cfg(test)]
mod tests;
