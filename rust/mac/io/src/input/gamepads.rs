//! A client's controllers on a Mac: each one a USB DualSense that macOS, Apple's GameController
//! and SDL take for a real one.
//!
//! Every client controller becomes a DualSense, whatever it is: an Xbox-style pad's buttons,
//! sticks and triggers sit where a DualSense has them, and rumble returns as it does. The pad
//! is the shared USB/IP DualSense without its audio interfaces, attached by the helper app
//! ([`super::usb_helper`]). Attaching and removing take a moment each and run aside, so one
//! controller never holds up another.

use super::usb_helper::{Ending, UsbipDriver};
use anyhow::{Context, Result};
use butterpollo_input_policy::{
    guide_hotkey::GUIDE_BUTTON_BIT,
    input::Input as Event,
    input_policy::{BackButton, Policy},
    usbip::{BUS_ID, attached},
};
use butterpollo_session::{
    gamepad_thread::{Driver, Pads},
    session::Warnings,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

pub type GamepadThread = butterpollo_session::gamepad_thread::GamepadThread<Gamepads>;

/// What the stream's card and the log say without the helper app.
pub const MISSING: &str = "Controllers need the free app MacUSBIP on this Mac. Install its app USBIP Client in Applications, then reconnect. Keyboard, mouse and picture work without it.";
/// The stream card's line for a controller that did not connect.
const START_FAILED: &str = "input_gamepad_start";
/// A controller whose pad did not connect is tried again this much later, when it is used.
const RETRY: Duration = Duration::from_secs(5);
/// A pad macOS dropped (the helper ended, the Mac slept) is attached again after this long.
const UNLINKED: Duration = Duration::from_secs(2);
/// The client's capabilities that say it sends motion.
const MOTION: u16 = 0x30;

/// The numbers controllers of every stream share, so no two pads carry one serial.
static SLOTS: Mutex<[bool; 16]> = Mutex::new([false; 16]);
struct Slot(u16);
impl Slot {
    fn reserve() -> Result<Self> {
        let mut slots = SLOTS.lock().unwrap();
        let id = slots
            .iter()
            .position(|used| !used)
            .context("no free controller slots")?;
        slots[id] = true;
        Ok(Self(id as u16))
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        SLOTS.lock().unwrap()[self.0 as usize] = false;
    }
}
impl attached::Slot for Slot {
    fn id(&self) -> u16 {
        self.0
    }
}

impl attached::Importer for UsbipDriver {
    fn start_thread() -> Box<dyn std::any::Any> {
        Box::new(())
    }
    fn connected(peer: std::net::SocketAddr, server: std::net::SocketAddr) -> Result<bool> {
        Self::connected(peer, server)
    }
    fn attach(&self, tcp: u16) -> Result<u32> {
        self.attach(tcp, BUS_ID)
    }
    fn detach(&self, hub: Option<u32>, tcp: u16, _linked: bool, close: impl FnOnce()) {
        // The helper removes the device from macOS, then the export closes.
        if let Err(error) = Self::close_owned(tcp, BUS_ID, hub) {
            tracing::warn!(error = format!("{error:#}"), "USB controller detach failed");
        }
        close();
    }
}

/// One attached pad. Dropping it removes it from macOS, which takes a moment.
trait Pad: Send {
    fn apply(&self, event: &Event);
    fn capabilities(&self, capabilities: u16);
    fn feedback(&self) -> Vec<(u16, Vec<u8>)>;
    /// Whether macOS still has it.
    fn linked(&self) -> bool;
}

type UsbDualSense = attached::DualSensePad<UsbipDriver, Slot>;
impl Pad for UsbDualSense {
    fn apply(&self, event: &Event) {
        UsbDualSense::apply(self, event)
    }
    fn capabilities(&self, capabilities: u16) {
        UsbDualSense::capabilities(self, capabilities)
    }
    fn feedback(&self) -> Vec<(u16, Vec<u8>)> {
        UsbDualSense::feedback(self)
    }
    fn linked(&self) -> bool {
        UsbDualSense::linked(self)
    }
}

/// Attaches a pad for the client's controller `id` with its arrival capabilities. Blocks until
/// macOS has it, it failed, or the flag says nobody wants it any more.
type Plug = dyn Fn(u16, u16, Arc<AtomicBool>) -> Result<Box<dyn Pad>> + Send + Sync;

fn plug_usb(id: u16, capabilities: u16, cancel: Arc<AtomicBool>) -> Result<Box<dyn Pad>> {
    anyhow::ensure!(
        !crate::process::console_moved_on(),
        "another user is using this Mac"
    );
    let driver = UsbipDriver::find_until_cancelled(cancel.clone()).context(MISSING)?;
    let slot = Slot::reserve()?;
    let pad = UsbDualSense::plug(driver, slot, id, capabilities, None, &cancel)?;
    Ok(Box::new(pad))
}

/// Removes a pad aside. The host's end waits for it.
fn remove(pad: Box<dyn Pad>) {
    let ending = Ending::begin();
    let spawned = std::thread::Builder::new()
        .name("pad-detach".into())
        .spawn(move || {
            drop(pad);
            drop(ending);
        });
    // A thread that did not start dropped the pad here already.
    if let Err(error) = spawned {
        tracing::warn!(%error, "a controller's removal thread did not start");
    }
}

struct Attaching {
    cancel: Arc<AtomicBool>,
    generation: u64,
}

/// An attachment that ended: the controller, which attempt, and what came of it.
type Outcome = (u16, u64, Result<Box<dyn Pad>>);

#[derive(Default)]
struct Finished {
    results: Vec<Outcome>,
    /// The pads closed: nobody collects any more.
    closed: bool,
}

struct Attached {
    pad: Box<dyn Pad>,
    unlinked: Option<Instant>,
}

pub struct Gamepads {
    plug: Arc<Plug>,
    policy: Policy,
    warnings: Arc<Warnings>,
    pads: BTreeMap<u16, Attached>,
    attaching: BTreeMap<u16, Attaching>,
    generation: u64,
    finished: Arc<Mutex<Finished>>,
    ready: Arc<AtomicBool>,
    wake: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Kind and capabilities each controller arrived with.
    arrivals: BTreeMap<u16, (u8, u16)>,
    /// Each controller's last state, and its hold-for-Guide emulation.
    states: BTreeMap<u16, (Event, BackButton)>,
    failed: BTreeMap<u16, Instant>,
    motion_requests: Vec<(u8, u16)>,
    guide_override: Option<u16>,
    started: Instant,
    unlinked_after: Duration,
}

impl Gamepads {
    fn open_with(policy: Policy, warnings: Arc<Warnings>) -> Result<Self> {
        // Said before a controller is used, and tried again when one is.
        UsbipDriver::find().context(MISSING)?;
        Ok(Self::with_plug(Arc::new(plug_usb), policy, warnings))
    }

    fn with_plug(plug: Arc<Plug>, policy: Policy, warnings: Arc<Warnings>) -> Self {
        Self {
            plug,
            policy,
            warnings,
            pads: BTreeMap::new(),
            attaching: BTreeMap::new(),
            generation: 0,
            finished: Arc::default(),
            ready: Arc::default(),
            wake: None,
            arrivals: BTreeMap::new(),
            states: BTreeMap::new(),
            failed: BTreeMap::new(),
            motion_requests: Vec::new(),
            guide_override: None,
            started: Instant::now(),
            unlinked_after: UNLINKED,
        }
    }

    /// Starts attaching controller `id`'s pad unless it has one, one is on its way, or the
    /// last try failed a moment ago.
    fn ensure(&mut self, id: u16) {
        if id >= 16 || self.pads.contains_key(&id) || self.attaching.contains_key(&id) {
            return;
        }
        if self.failed.get(&id).is_some_and(|at| at.elapsed() < RETRY) {
            return;
        }
        self.generation += 1;
        let generation = self.generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let capabilities = self.arrivals.get(&id).map_or(0, |arrival| arrival.1);
        let (plug, finished, ready, wake) = (
            self.plug.clone(),
            self.finished.clone(),
            self.ready.clone(),
            self.wake.clone(),
        );
        let flag = cancel.clone();
        let ending = Ending::begin();
        let spawned = std::thread::Builder::new()
            .name("pad-attach".into())
            .spawn(move || {
                let result = plug(id, capabilities, flag.clone());
                let unwanted = {
                    let mut finished = finished.lock().unwrap();
                    if finished.closed || flag.load(Ordering::Acquire) {
                        Some(result)
                    } else {
                        finished.results.push((id, generation, result));
                        None
                    }
                };
                // A pad nobody waits for leaves here, off every other thread.
                let collected = unwanted.is_none();
                drop(unwanted);
                drop(ending);
                if collected {
                    ready.store(true, Ordering::Release);
                    if let Some(wake) = wake {
                        wake();
                    }
                }
            });
        match spawned {
            Ok(_) => {
                self.attaching.insert(id, Attaching { cancel, generation });
            }
            Err(error) => self.fail(id, &anyhow::Error::new(error)),
        }
    }

    fn fail(&mut self, id: u16, error: &anyhow::Error) {
        tracing::warn!(
            controller = id,
            error = format!("{error:#}"),
            "a controller's pad did not connect to this Mac"
        );
        self.failed.insert(id, Instant::now());
        self.warnings.set(
            START_FAILED,
            format!(
                "A controller did not connect to this Mac ({error:#}). Rubylight tries again when it is used; keyboard and mouse work meanwhile."
            ),
        );
    }

    /// Stops an attachment under way. Its pad, if it still comes, leaves on its own thread.
    fn cancel(&mut self, id: u16) {
        if let Some(attaching) = self.attaching.remove(&id) {
            let _finished = self.finished.lock().unwrap();
            attaching.cancel.store(true, Ordering::Release);
        }
    }

    fn unplug(&mut self, id: u16) {
        self.cancel(id);
        if let Some(attached) = self.pads.remove(&id) {
            remove(attached.pad);
        }
        self.states.remove(&id);
        self.failed.remove(&id);
        // Also after an arrival took the failure back to try again.
        if self.failed.is_empty() {
            self.warnings.clear(START_FAILED);
        }
        if self.guide_override == Some(id) {
            self.guide_override = None;
        }
    }

    /// Takes in the pads that finished attaching, and attaches again one macOS dropped.
    fn collect(&mut self) {
        if self.ready.swap(false, Ordering::AcqRel) {
            let results = std::mem::take(&mut self.finished.lock().unwrap().results);
            for (id, generation, result) in results {
                if self
                    .attaching
                    .get(&id)
                    .is_none_or(|attaching| attaching.generation != generation)
                {
                    // Cancelled as it finished.
                    if let Ok(pad) = result {
                        remove(pad);
                    }
                    continue;
                }
                self.attaching.remove(&id);
                match result {
                    Ok(pad) => {
                        tracing::info!(
                            controller = id,
                            "a controller connected to this Mac as a DualSense"
                        );
                        self.failed.remove(&id);
                        if self.failed.is_empty() {
                            self.warnings.clear(START_FAILED);
                        }
                        self.pads.insert(
                            id,
                            Attached {
                                pad,
                                unlinked: None,
                            },
                        );
                        self.submit(id);
                        let capabilities = self.arrivals.get(&id).map_or(0, |arrival| arrival.1);
                        if capabilities & MOTION != 0 {
                            self.motion_requests.push((id as u8, capabilities));
                        }
                    }
                    Err(error) => self.fail(id, &error),
                }
            }
        }
        let now = Instant::now();
        let mut dropped = Vec::new();
        let unlinked_after = self.unlinked_after;
        for (id, attached) in &mut self.pads {
            if attached.pad.linked() {
                attached.unlinked = None;
            } else if now.duration_since(*attached.unlinked.get_or_insert(now)) >= unlinked_after {
                dropped.push(*id);
            }
        }
        for id in dropped {
            tracing::warn!(
                controller = id,
                "macOS dropped a controller's pad; attaching it again"
            );
            if let Some(attached) = self.pads.remove(&id) {
                remove(attached.pad);
            }
            self.ensure(id);
        }
    }

    /// Sends controller `id`'s last state to its pad, with Guide held when asked for.
    fn submit(&mut self, id: u16) {
        let Some(attached) = self.pads.get(&id) else {
            return;
        };
        let Some((state, back)) = self.states.get_mut(&id) else {
            if self.guide_override == Some(id) {
                attached.pad.apply(&neutral(id, GUIDE_BUTTON_BIT));
            }
            return;
        };
        let Event::Controller {
            active,
            buttons,
            left_trigger,
            right_trigger,
            sticks,
            ..
        } = *state
        else {
            return;
        };
        let mut buttons = back.update_with_chord(
            buttons,
            self.started.elapsed(),
            self.policy.back_button_timeout,
            self.policy.guide_button_chord.buttons(),
        );
        if self.guide_override == Some(id) {
            buttons |= GUIDE_BUTTON_BIT;
        }
        attached.pad.apply(&Event::Controller {
            id,
            active,
            buttons,
            left_trigger,
            right_trigger,
            sticks,
        });
    }

    pub fn apply(&mut self, event: &Event) -> Result<()> {
        match event {
            Event::Arrival {
                id,
                kind,
                capabilities,
                ..
            } => {
                let id = u16::from(*id);
                if id >= 16 {
                    return Ok(());
                }
                self.arrivals.insert(id, (*kind, *capabilities));
                // A controller that arrives again is tried again at once.
                self.failed.remove(&id);
                match self.pads.get(&id) {
                    Some(attached) => {
                        attached.pad.capabilities(*capabilities);
                        if *capabilities & MOTION != 0 {
                            self.motion_requests.push((id as u8, *capabilities));
                        }
                    }
                    None => self.ensure(id),
                }
            }
            Event::Controller { id, active, .. } => {
                // Also one whose pad never connected: its buttons and failure are not the next one's.
                let gone: BTreeSet<u16> = self
                    .pads
                    .keys()
                    .chain(self.attaching.keys())
                    .chain(self.failed.keys())
                    .chain(self.states.keys())
                    .copied()
                    .filter(|pad| active & (1 << pad) == 0)
                    .collect();
                for pad in gone {
                    self.unplug(pad);
                    self.arrivals.remove(&pad);
                }
                if *id >= 16 || active & (1 << id) == 0 {
                    return Ok(());
                }
                self.ensure(*id);
                self.states
                    .entry(*id)
                    .or_insert_with(|| (event.clone(), BackButton::default()))
                    .0 = event.clone();
                self.submit(*id);
            }
            Event::Motion { id, .. }
            | Event::ControllerTouch { id, .. }
            | Event::Battery { id, .. } => {
                // Only arrival and state make a pad: these can come after it left.
                if let Some(attached) = self.pads.get(&u16::from(*id)) {
                    attached.pad.apply(event);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn neutral(id: u16, buttons: u32) -> Event {
    Event::Controller {
        id,
        active: 1 << id,
        buttons,
        left_trigger: 0,
        right_trigger: 0,
        sticks: [0; 4],
    }
}

impl Drop for Gamepads {
    fn drop(&mut self) {
        let unwanted = {
            let mut finished = self.finished.lock().unwrap();
            finished.closed = true;
            for attaching in self.attaching.values() {
                attaching.cancel.store(true, Ordering::Release);
            }
            std::mem::take(&mut finished.results)
        };
        for (.., result) in unwanted {
            if let Ok(pad) = result {
                remove(pad);
            }
        }
        for (_, attached) in std::mem::take(&mut self.pads) {
            remove(attached.pad);
        }
        self.warnings.clear(START_FAILED);
    }
}

/// Wakes the controllers' thread: a flag and a condition, since it waits on nothing else.
#[derive(Default)]
pub struct Signal {
    set: Mutex<bool>,
    wake: Condvar,
}

impl Driver for Gamepads {
    type Signal = Signal;
    type Source = ();
    fn signal() -> io::Result<Self::Signal> {
        Ok(Signal::default())
    }
    fn notify(signal: &Self::Signal) -> io::Result<()> {
        *signal.set.lock().unwrap() = true;
        signal.wake.notify_all();
        Ok(())
    }
    /// As the threads that carry the keyboard and the pictures.
    fn with_priority(run: impl FnOnce()) {
        // SAFETY: changes only this thread, which the controllers have to themselves.
        let status = unsafe {
            libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0)
        };
        if status != 0 {
            tracing::debug!(status, "controllers keep the default priority");
        }
        run();
    }
    fn sources(_signal: &Self::Signal) -> Vec<Self::Source> {
        Vec::new()
    }
    fn wait(
        signal: &Self::Signal,
        _sources: &mut [Self::Source],
        timeout: Option<Duration>,
    ) -> io::Result<()> {
        let mut set = signal.set.lock().unwrap();
        let deadline = timeout.map(|timeout| Instant::now() + timeout);
        while !*set {
            match deadline {
                None => set = signal.wake.wait(set).unwrap(),
                Some(deadline) => {
                    let now = Instant::now();
                    if now >= deadline {
                        break;
                    }
                    set = signal.wake.wait_timeout(set, deadline - now).unwrap().0;
                }
            }
        }
        *set = false;
        Ok(())
    }
    fn open(_profile: u16, policy: Policy, warnings: Arc<Warnings>) -> Result<Self> {
        Self::open_with(policy, warnings)
    }
    fn unavailable(error: &anyhow::Error) -> String {
        format!("{error:#}")
    }
}

impl Pads for Gamepads {
    fn warnings(&mut self, warnings: Arc<Warnings>) {
        self.warnings = warnings;
    }
    fn set_policy(&mut self, policy: Policy) -> Result<()> {
        self.policy = policy;
        Ok(())
    }
    fn apply(&mut self, event: &Event) -> Result<()> {
        Self::apply(self, event)
    }
    fn refresh(&mut self) -> Result<()> {
        self.collect();
        // Holding a button for Guide fires without a new packet from the client.
        if self.policy.back_button_timeout.is_some() {
            let ids: Vec<u16> = self.pads.keys().copied().collect();
            for id in ids {
                self.submit(id);
            }
        }
        Ok(())
    }
    fn motion_requests(&mut self) -> Vec<(u8, u16)> {
        std::mem::take(&mut self.motion_requests)
    }
    fn feedback(&mut self) -> Vec<(u16, u16, Vec<u8>)> {
        self.pads
            .iter()
            .flat_map(|(id, attached)| {
                attached
                    .pad
                    .feedback()
                    .into_iter()
                    .map(|(kind, data)| (*id, kind, data))
            })
            .collect()
    }
    fn unstarted(&self) -> u16 {
        let without = self.attaching.keys().chain(self.failed.keys());
        without.fold(0, |mask, id| mask | (1 << id))
    }
    fn failed(&self) -> u16 {
        // One that is tried again meanwhile is not lost yet.
        let failed = self.failed.keys();
        failed
            .filter(|&id| !self.attaching.contains_key(id))
            .fold(0, |mask, id| mask | (1 << id))
    }
    fn motion_supported(&self, id: u16) -> bool {
        self.pads.contains_key(&id) || self.attaching.contains_key(&id)
    }
    fn plugged(&self) -> bool {
        !self.pads.is_empty() || !self.attaching.is_empty()
    }
    fn set_wake(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.wake = Some(wake);
    }
    fn attach_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }
    fn release_all(&mut self) -> Result<()> {
        self.guide_override = None;
        let ids: Vec<u16> = self.states.keys().copied().collect();
        for id in ids {
            self.states
                .insert(id, (neutral(id, 0), BackButton::default()));
            self.submit(id);
        }
        Ok(())
    }
    fn set_guide_override(&mut self, pressed: bool) -> Result<()> {
        let held = self.guide_override.take();
        // The lowest controller there is. None is plugged for the hotkey alone.
        let id = if pressed {
            self.pads.keys().next().copied()
        } else {
            None
        };
        self.guide_override = id;
        for id in held.into_iter().chain(id) {
            self.submit(id);
        }
        Ok(())
    }
    fn refused_for_good(error: &anyhow::Error) -> bool {
        // Nothing to wait for until the app is installed.
        error.to_string() == MISSING
    }
}

#[cfg(test)]
mod tests;
