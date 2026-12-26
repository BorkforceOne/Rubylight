//! Lease and retirement decisions, with WindowServer and the clock supplied by the platform.

use super::{Size, VirtualOptions, platform::MAX_PIXELS};
use crate::{
    cg::OnlineDisplay,
    display::{Timing, timing_matches_exact},
};
use anyhow::{Context, Result, ensure};
use butterpollo_media_policy::display_policy::virtual_identity;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

pub(crate) const VENDOR: u32 = 0x5254;
pub(super) const POLL: Duration = Duration::from_millis(20);
const APPEAR: Duration = Duration::from_millis(1500);
const DISAPPEAR: Duration = Duration::from_millis(1500);
const SERIALS: u32 = 8;

pub(in crate::display) trait Platform {
    type Display;
    type Hold;

    fn hold(&self) -> Result<Self::Hold>;
    fn awake(&self) -> Result<bool>;
    fn online(&self) -> Result<Vec<OnlineDisplay>>;
    fn create(&self, serial: u32) -> Result<(u32, Self::Display)>;
    fn apply(&self, display: &Self::Display, mode: Timing) -> Result<()>;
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

pub(super) fn identity(stable_id: &str) -> Identity {
    virtual_identity(stable_id)
}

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
}

struct Retiring<P: Platform> {
    identity: Identity,
    id: u32,
    serial: u32,
    phase: Retirement<P>,
}

enum Retirement<P: Platform> {
    Asleep(Native<P>),
    Removing { _hold: P::Hold, until: Instant },
    TimedOut,
}

pub(in crate::display) struct Owner<P: Platform> {
    platform: P,
    live: BTreeMap<Identity, Live<P>>,
    retiring: Vec<Retiring<P>>,
    stopping: bool,
}

pub(super) fn valid_mode((w, h, mhz): Timing) -> bool {
    (1..=MAX_PIXELS).contains(&w) && (1..=MAX_PIXELS).contains(&h) && mhz != 0
}

impl<P: Platform> Owner<P> {
    pub fn new(platform: P) -> Self {
        Self {
            platform,
            live: BTreeMap::new(),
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
            self.platform.apply(&native.display, mode)?;
            ensure!(
                self.wait(APPEAR, || Ok(
                    self.platform.visible(id) && self.shows(id, mode)
                ))?,
                "the virtual display did not appear at its requested mode, {mode:?}; it is {}, showing {:?}",
                if self.platform.visible(id) {
                    "on"
                } else {
                    "off"
                },
                self.platform.shown(id)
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
        ensure!(valid_mode(mode), "invalid virtual display mode");
        if let Some(view) = self.live.get(&key).map(|live| live.view) {
            ensure!(!view.resizing, "the virtual display is changing size");
            if !options.joins {
                let now = view.mode;
                ensure!(
                    (now.0, now.1) == (mode.0, mode.1),
                    "another stream uses this virtual display at {}x{}",
                    now.0,
                    now.1
                );
                if mode.2 > now.2
                    && let Err(error) = self.change(key, mode)
                {
                    tracing::warn!(%error, "the shared virtual display keeps its refresh");
                }
            }
            let live = self
                .live
                .get_mut(&key)
                .context("the virtual display is gone")?;
            live.view.users += 1;
            return Ok((live.view, true));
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
        self.live.insert(key, Live { native, view });
        Ok((view, false))
    }

    pub fn change(&mut self, key: Identity, mode: Timing) -> Result<View> {
        ensure!(valid_mode(mode), "invalid virtual display mode");
        let live = self.live.get(&key).context("the virtual display is gone")?;
        let before = live.view;
        if before.mode == mode && self.shows(before.id, mode) {
            return Ok(before);
        }
        let applied = self
            .platform
            .apply(&live.native.display, mode)
            .and_then(|()| {
                ensure!(
                    self.wait(APPEAR, || Ok(self.shows(before.id, mode)))?,
                    "macOS did not show the virtual display at its requested mode"
                );
                Ok(())
            });
        if let Err(error) = applied {
            let restored = self
                .platform
                .apply(&live.native.display, before.mode)
                .and_then(|()| self.wait(APPEAR, || Ok(self.shows(before.id, before.mode))));
            if !matches!(restored, Ok(true)) {
                tracing::warn!(
                    ?restored,
                    "macOS could not restore the virtual display mode"
                );
            }
            return Err(error);
        }
        let live = self
            .live
            .get_mut(&key)
            .context("the virtual display is gone")?;
        live.view.mode = mode;
        Ok(live.view)
    }

    pub fn set_mode(&mut self, key: Identity, mode: Timing) -> Result<()> {
        let view = self
            .live
            .get(&key)
            .context("the virtual display is gone")?
            .view;
        ensure!(
            view.users == 1 && !view.resizing,
            "another stream or mode change uses this virtual display"
        );
        self.change(key, mode)?;
        Ok(())
    }

    pub fn rate(&mut self, key: Identity, mhz: u32, lower: bool) -> Result<u32> {
        let view = self
            .live
            .get(&key)
            .context("the virtual display is gone")?
            .view;
        let (w, h, now) = view.mode;
        if view.resizing || mhz == now || mhz < now && (!lower || view.users > 1) {
            return Ok(now);
        }
        Ok(self.change(key, (w, h, mhz))?.mode.2)
    }

    pub fn reshape(&mut self, key: Identity, size: Size, reserved: bool) -> Result<()> {
        let view = self
            .live
            .get(&key)
            .context("the virtual display is gone")?
            .view;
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
        let view = &mut self
            .live
            .get_mut(&key)
            .context("the virtual display is gone")?
            .view;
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
        let view = self
            .live
            .get(&key)
            .context("the virtual display is gone")?
            .view;
        if !view.resizing {
            self.change(key, view.mode)?;
        }
        Ok(())
    }

    pub fn feed(&mut self, key: Identity) -> Result<View> {
        let view = self
            .live
            .get(&key)
            .context("the virtual display is gone")?
            .view;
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
        let live = self
            .live
            .get_mut(&key)
            .context("the virtual display is gone")?;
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
            phase: Retirement::Asleep(native),
        });
        self.maintain();
    }

    pub fn release(&mut self, key: Identity) {
        if let Some(live) = self.live.get_mut(&key) {
            live.view.users -= 1;
            if live.view.users == 0
                && let Some(live) = self.live.remove(&key)
            {
                self.retire(key, live.native);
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
                phase: Retirement::Asleep(live.native),
            });
        }
        self.maintain();
    }

    pub fn maintain(&mut self) {
        if self.retiring.is_empty() {
            return;
        }
        let awake = self.platform.awake().unwrap_or(false);
        let online = self.platform.online().ok();
        self.retiring.retain_mut(|retiring| {
            let gone = online.as_ref().is_some_and(|list| {
                !list.iter().any(|d| {
                    d.id == retiring.id && d.vendor == VENDOR && d.serial == retiring.serial
                })
            });
            let now = self.platform.now();
            match &retiring.phase {
                Retirement::Asleep(_) if awake => {
                    let phase = std::mem::replace(&mut retiring.phase, Retirement::TimedOut);
                    if let Retirement::Asleep(native) = phase {
                        self.platform.release(native.display);
                        retiring.phase = Retirement::Removing {
                            _hold: native.hold,
                            until: now + DISAPPEAR,
                        };
                    }
                    // Observe the online list again after releasing before we drop the hold.
                    true
                }
                Retirement::Asleep(_) => true,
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
        self.retiring.is_empty()
    }

    pub fn stopped(&self) -> bool {
        self.stopping && self.settled()
    }

    pub fn wait_interval(&self) -> Duration {
        if self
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
