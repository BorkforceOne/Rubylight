//! Drive lease decisions through a fake WindowServer with explicit time and sleep.

use super::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

const INITIAL: Timing = (2560, 1440, 120_000);
const SMALLER: Timing = (1920, 1080, 60_000);

struct Fake {
    now: Cell<Instant>,
    awake: Cell<bool>,
    unknown: Cell<bool>,
    holds: Rc<Cell<usize>>,
    native: RefCell<Vec<OnlineDisplay>>,
    modes: RefCell<BTreeMap<u32, Timing>>,
    next_id: Cell<u32>,
    linger: Cell<bool>,
    refused_mode: Cell<Option<Timing>>,
    lost_apply: Cell<Option<Timing>>,
    /// What macOS shows whatever is applied, until a mode is picked.
    remembered: Cell<Option<Timing>>,
    picked: RefCell<Vec<Timing>>,
    /// A helper that hangs and takes long to end.
    pick_hangs: Cell<bool>,
    released: RefCell<Vec<u32>>,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            now: Cell::new(Instant::now()),
            awake: Cell::new(true),
            unknown: Cell::default(),
            holds: Rc::default(),
            native: RefCell::default(),
            modes: RefCell::default(),
            next_id: Cell::new(200),
            linger: Cell::new(false),
            refused_mode: Cell::default(),
            lost_apply: Cell::default(),
            remembered: Cell::default(),
            picked: RefCell::default(),
            pick_hangs: Cell::default(),
            released: RefCell::default(),
        }
    }
}

struct Hold(Rc<Cell<usize>>);

impl Drop for Hold {
    fn drop(&mut self) {
        self.0.set(self.0.get() - 1);
    }
}

impl Fake {
    fn unplug(&self, id: u32) {
        self.native.borrow_mut().retain(|d| d.id != id);
        self.modes.borrow_mut().remove(&id);
    }
}

impl Platform for Fake {
    type Display = u32;
    type Hold = Hold;

    fn hold(&self) -> Result<Hold> {
        self.holds.set(self.holds.get() + 1);
        Ok(Hold(self.holds.clone()))
    }

    fn awake(&self) -> Result<bool> {
        ensure!(!self.unknown.get(), "power state unavailable");
        Ok(self.awake.get())
    }

    fn online(&self) -> Result<Vec<OnlineDisplay>> {
        Ok(self.native.borrow().clone())
    }

    fn create(&self, serial: u32) -> Result<(u32, u32)> {
        assert!(self.awake.get() && self.holds.get() > 0);
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        self.native.borrow_mut().push(OnlineDisplay {
            id,
            vendor: VENDOR,
            serial,
        });
        Ok((id, id))
    }

    fn apply(&self, id: &u32, mode: Timing) -> Result<()> {
        ensure!(
            self.refused_mode.get() != Some(mode),
            "fake refused the mode"
        );
        if self.lost_apply.get() != Some(mode) {
            let shown = self.remembered.get().unwrap_or(mode);
            self.modes.borrow_mut().insert(*id, shown);
        }
        Ok(())
    }

    fn pick(&self, id: u32, mode: Timing, until: Instant) -> Result<()> {
        assert!(self.now() < until);
        self.picked.borrow_mut().push(mode);
        if self.pick_hangs.get() {
            self.now.set(until + Duration::from_millis(500));
            anyhow::bail!("fake helper hangs");
        }
        ensure!(self.lost_apply.get() != Some(mode), "fake lists no mode");
        self.modes.borrow_mut().insert(id, mode);
        Ok(())
    }

    fn visible(&self, id: u32) -> bool {
        self.native.borrow().iter().any(|display| display.id == id)
    }

    fn shown(&self, id: u32) -> Option<Timing> {
        self.modes.borrow().get(&id).copied()
    }

    fn release(&self, id: u32) {
        assert!(self.awake.get() && self.holds.get() > 0);
        self.released.borrow_mut().push(id);
        if !self.linger.get() {
            self.unplug(id);
        }
    }

    fn now(&self) -> Instant {
        self.now.get()
    }

    fn pause(&self, duration: Duration) {
        self.now.set(self.now() + duration);
    }
}

fn acquired(owner: &mut Owner<Fake>, key: Identity) -> View {
    owner
        .acquire(key, INITIAL, &VirtualOptions::default())
        .unwrap()
        .0
}

#[test]
fn joins_use_one_display_and_can_only_raise_its_refresh_while_shared() {
    let mut owner = Owner::new(Fake::default());
    let key = identity("client");
    let first = acquired(&mut owner, key);
    let join = VirtualOptions {
        joins: true,
        ..VirtualOptions::default()
    };
    let (second, attached) = owner.acquire(key, SMALLER, &join).unwrap();
    assert!(attached);
    assert_eq!(
        (second.id, second.mode, second.users),
        (first.id, INITIAL, 2)
    );
    assert!(
        owner
            .acquire(key, SMALLER, &VirtualOptions::default())
            .is_err()
    );
    assert!(owner.reshape(key, (1920, 1080), false).is_err());
    assert_eq!(owner.rate(key, 60_000, true).unwrap(), 120_000);
    assert_eq!(owner.rate(key, 144_000, false).unwrap(), 144_000);
    assert_eq!(owner.view()[&key].id, first.id);
    owner.release(key);
    assert!(owner.platform.released.borrow().is_empty());
    assert_eq!(owner.rate(key, 60_000, true).unwrap(), 60_000);
    owner.release(key);
    assert_eq!(owner.platform.released.borrow().as_slice(), &[first.id]);
    assert_eq!(owner.platform.holds.get(), 1);
    owner.maintain();
    assert!(owner.settled());
    assert_eq!(owner.platform.holds.get(), 0);
}

#[test]
fn mode_changes_wait_for_coregraphics_and_keep_the_same_output() {
    let mut owner = Owner::new(Fake::default());
    let key = identity("client");
    let first = acquired(&mut owner, key);
    owner.platform.lost_apply.set(Some(SMALLER));
    let started = owner.platform.now();
    assert!(owner.change(key, SMALLER).is_err());
    assert_eq!(owner.platform.now() - started, CHANGE);
    assert_eq!(owner.platform.shown(first.id), Some(INITIAL));
    assert_eq!(owner.view()[&key].mode, INITIAL);
    owner.platform.lost_apply.set(None);
    let changed = owner.change(key, SMALLER).unwrap();
    assert_eq!(
        (changed.id, changed.generation, changed.mode),
        (first.id, first.generation, SMALLER)
    );
    assert_eq!(owner.platform.shown(first.id), Some(SMALLER));
}

#[test]
fn a_display_macos_brings_back_at_another_size_gets_the_wanted_one() {
    let mut owner = Owner::new(Fake::default());
    let key = identity("client");
    acquired(&mut owner, key);
    assert!(
        owner.platform.picked.borrow().is_empty(),
        "nothing to correct"
    );
    owner.release(key);
    owner.maintain();
    owner.platform.remembered.set(Some(INITIAL));
    let (view, _) = owner
        .acquire(key, SMALLER, &VirtualOptions::default())
        .unwrap();
    assert_eq!(owner.platform.shown(view.id), Some(SMALLER));
    let faster = (1920, 1080, 120_000);
    owner.change(key, faster).unwrap();
    assert_eq!(owner.platform.shown(view.id), Some(faster));
    assert_eq!(*owner.platform.picked.borrow(), [SMALLER, faster]);
    owner.platform.awake.set(false);
    assert!(owner.change(key, SMALLER).is_err());
    assert_eq!(owner.platform.picked.borrow().len(), 2);
}

#[test]
fn a_helper_that_hangs_leaves_the_caller_its_answer() {
    let mut owner = Owner::new(Fake::default());
    let key = identity("client");
    acquired(&mut owner, key);
    owner.platform.remembered.set(Some((1280, 720, 60_000)));
    owner.platform.pick_hangs.set(true);
    let started = owner.platform.now();
    assert!(owner.change(key, SMALLER).is_err());
    let changing = owner.platform.now() - started;
    assert_eq!(owner.platform.picked.borrow().len(), 2, "and back");
    // Creating one may also wait for the last one's removal, for the screen and for the display.
    let most = DISAPPEAR + APPEAR + changing / 2 + APPEAR;
    assert!(changing.max(most) < super::super::COMMAND_BUDGET);
}

#[test]
fn a_failed_first_mode_retires_the_new_display_before_retrying() {
    let mut owner = Owner::new(Fake::default());
    let key = identity("client");
    owner.platform.refused_mode.set(Some(INITIAL));
    assert!(
        owner
            .acquire(key, INITIAL, &VirtualOptions::default())
            .is_err()
    );
    assert!(owner.view().is_empty());
    assert_eq!(owner.platform.released.borrow().len(), 1);
    owner.platform.refused_mode.set(None);
    let next = acquired(&mut owner, key);
    assert!(!owner.platform.released.borrow().contains(&next.id));
    assert_eq!(owner.platform.holds.get(), 1);
}

#[test]
fn retirement_waits_for_wake_and_for_the_online_list_before_dropping_the_hold() {
    let mut owner = Owner::new(Fake::default());
    let key = identity("client");
    let first = acquired(&mut owner, key);
    owner.platform.awake.set(false);
    owner.stop();
    owner.platform.pause(Duration::from_secs(5));
    owner.maintain();
    assert!(!owner.settled());
    assert!(owner.platform.released.borrow().is_empty());
    assert_eq!(owner.platform.holds.get(), 1);
    assert!(
        owner
            .acquire(key, INITIAL, &VirtualOptions::default())
            .is_err()
    );
    owner.platform.awake.set(true);
    owner.platform.linger.set(true);
    owner.maintain();
    assert_eq!(owner.platform.released.borrow().as_slice(), &[first.id]);
    assert_eq!(owner.platform.holds.get(), 1);
    owner.platform.unplug(first.id);
    owner.maintain();
    assert!(owner.stopped());
    assert_eq!(owner.platform.holds.get(), 0);
}

#[test]
fn a_delayed_unplug_releases_the_assertion_after_its_budget() {
    let mut owner = Owner::new(Fake::default());
    let key = identity("client");
    let first = acquired(&mut owner, key);
    owner.platform.linger.set(true);
    owner.release(key);
    owner.platform.pause(DISAPPEAR);
    owner.maintain();
    assert_eq!(owner.platform.holds.get(), 0);
    assert!(!owner.settled());
    // The device is not locked out meanwhile: its next display takes another serial.
    let second = acquired(&mut owner, key);
    assert_ne!(second.serial, first.serial);
    owner.platform.unplug(first.id);
    owner.maintain();
    assert!(owner.settled());
}

#[test]
fn a_crash_leftover_only_reserves_its_serial_and_a_lost_live_display_gets_a_generation() {
    let mut owner = Owner::new(Fake::default());
    let key = identity("client");
    let mut serials = serial_pool(key);
    let stale_serial = serials.next().unwrap();
    owner.platform.native.borrow_mut().push(OnlineDisplay {
        id: 10,
        vendor: VENDOR,
        serial: stale_serial,
    });
    let physical_serial = serials.next().unwrap();
    owner.platform.native.borrow_mut().push(OnlineDisplay {
        id: 11,
        vendor: 0x1234,
        serial: physical_serial,
    });
    let first = acquired(&mut owner, key);
    assert_eq!(first.serial, physical_serial);
    owner.platform.unplug(first.id);
    let recovered = owner.feed(key).unwrap();
    assert_ne!(first.id, recovered.id);
    assert_eq!(recovered.generation, first.generation + 1);
    assert_eq!(recovered.mode, INITIAL);
    assert_eq!(owner.view().keys().copied().collect::<Vec<_>>(), [key]);
    assert!(
        owner
            .platform
            .online()
            .unwrap()
            .iter()
            .any(|display| display.id == 10)
    );
}

#[test]
fn a_foldable_resize_excludes_joins_and_retiming_until_it_releases_the_reservation() {
    let mut owner = Owner::new(Fake::default());
    let key = identity("foldable");
    let sizes = [(2560, 1440), (1920, 1080)];
    let options = VirtualOptions {
        screens: Some(sizes),
        ..VirtualOptions::default()
    };
    let (initial, _) = owner.acquire(key, INITIAL, &options).unwrap();
    assert!(owner.reserve(key, sizes).unwrap());
    assert!(owner.acquire(key, INITIAL, &options).is_err());
    assert!(owner.reshape(key, sizes[1], false).is_err());
    assert_eq!(owner.rate(key, 144_000, false).unwrap(), 120_000);
    owner.reshape(key, sizes[1], true).unwrap();
    assert_eq!(owner.view()[&key].mode, (1920, 1080, 120_000));
    owner.unreserve(key);
    assert_eq!(owner.rate(key, SMALLER.2, true).unwrap(), SMALLER.2);
    assert_eq!(owner.view()[&key].id, initial.id);
}

#[test]
fn creating_a_display_does_not_wake_an_asleep_screen() {
    let mut owner = Owner::new(Fake::default());
    owner.platform.awake.set(false);
    let started = owner.platform.now();
    let result = owner.acquire(identity("client"), INITIAL, &VirtualOptions::default());
    assert!(result.is_err());
    assert_eq!(owner.platform.now() - started, APPEAR);
    assert!(!owner.platform.awake.get());
    assert_eq!(owner.platform.holds.get(), 0);
    assert!(owner.platform.online().unwrap().is_empty());
}

#[test]
fn deferred_removal_never_keeps_a_power_assertion_indefinitely() {
    for gone in [true, false] {
        let mut owner = Owner::new(Fake::default());
        let key = identity("client");
        let first = acquired(&mut owner, key);
        owner.platform.awake.set(false);
        owner.release(key);
        owner.platform.unknown.set(true);
        for _ in 0..3 {
            owner.platform.pause(RETIRE_HOLD);
            owner.maintain();
            assert_eq!(owner.platform.holds.get(), 0);
            assert!(owner.platform.released.borrow().is_empty());
        }
        if gone {
            owner.platform.unplug(first.id);
        } else {
            owner.platform.unknown.set(false);
            owner.platform.awake.set(true);
        }
        owner.maintain();
        assert_eq!(owner.platform.released.borrow().len(), usize::from(!gone));
        owner.maintain();
        assert!(owner.settled());
        assert_eq!(owner.platform.holds.get(), 0);
    }
}
