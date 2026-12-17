//! Worker-side audio device checks and the opt-in playback diagnostics.
//!
//! [`ChildPlaybackPin`] runs inside an active, verified limited RDP child
//! worker on the live `WinSta0\Default` input desktop. Its read-only check confirms
//! the child session exposes exactly one active render endpoint matching all
//! three default roles, zero active capture endpoints, and all three capture
//! defaults positively absent (`E_NOTFOUND`, never treating query errors as
//! absence). Any endpoint notification, topology or metadata drift, worker
//! recheck failure, query uncertainty, or wrong-thread call permanently
//! invalidates the pin. Only a diagnostic observation can separately request
//! a bounded WASAPI silence or tone test on that same render endpoint.
//!
//! The private helper instead starts with RDP audio disabled. Its distinct
//! check requires no active endpoint or default in either direction. A change
//! withdraws the helper's media feeds even if the topology returns to normal.
//!
//! Endpoint observation is diagnostic evidence only. It never proves audio
//! isolation, exclusivity, ownership, or absence of sound leakage, and it
//! never records, logs identifiers, mutates audio policy,
//! grants authorization, touches credentials, or affects applications.

use super::super::{
    notify::{EndpointWatch, NotifyFilter},
    policy,
};
use super::{DeviceRecord, PinnedDevice, nonempty_norm, read_endpoints};
use crate::{
    os_helpers::ComGuard,
    workstation::identity::{SettingsWorker, WatchRole, WorkerIdentity, WorkerObservation},
};
use anyhow::{Result, bail, ensure};
use std::{
    cell::RefCell,
    marker::PhantomData,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread::ThreadId,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::ERROR_NOT_FOUND,
        Media::Audio::{DEVICE_STATE_ACTIVE, EDataFlow, eCapture, eRender},
    },
    core::HRESULT,
};

/// Opaque read-only worker-side pin of the child session's single active
/// playback endpoint for the silent-audio diagnostic only.
///
/// Retain and call [`Self::recheck`] on the same thread that called
/// [`Self::acquire`]. Success confirms only that the verified worker and the
/// exact observed audio topology remained unchanged without notifications; it
/// never proves audio isolation or authorizes workstation use.
pub struct ChildPlaybackPin {
    owner: ThreadId,
    worker: SettingsWorker,
    state: RefCell<ChildPinCore>,
    events: Arc<AtomicU64>,
    // Dropped before `_com` so COM remains initialized while unregistering.
    _watch: EndpointWatch,
    _com: ComGuard,
    _not_send: PhantomData<Rc<()>>,
}

/// Local monotonic markers from a diagnostic that lost its original device
/// during silent playback. There is deliberately no endpoint or stream here.
pub struct InterruptedPlayback {
    pub started: Instant,
    pub offered: Instant,
    pub last_write: Instant,
    pub stopped: Instant,
}

impl ChildPlaybackPin {
    /// Verify the limited RDP worker on the default desktop, register an
    /// active endpoint notification watch for all changes, and pin the child's
    /// single active render endpoint with all capture endpoints and defaults
    /// positively absent.
    pub fn acquire(worker: &WorkerIdentity) -> Result<Self> {
        Self::acquire_mode(SettingsWorker::Verified(worker.clone()), Mode::Render)
    }

    /// The installed private helper disables RDP playback and capture.
    /// Never accept a newly visible output as a substitute for no audio.
    pub(crate) fn require_audio_off(worker: &WorkerIdentity) -> Result<Self> {
        Self::acquire_mode(SettingsWorker::Verified(worker.clone()), Mode::Off)
    }

    /// Record the actual initial topology without configuring endpoints.
    /// This watch can never satisfy a private worker's route checks.
    pub fn observe(worker: &WorkerObservation) -> Result<Self> {
        Self::acquire_mode(SettingsWorker::Diagnostic(worker.clone()), Mode::Observe)
    }

    /// Separate probe-only operation. Require a live limited observation and
    /// the exact single child render endpoint with capture absent. Use only
    /// WASAPI silence, never microphone or user audio. Never available on a
    /// production feed or an audio-off watch.
    pub fn exercise_silence(&self, progress: impl FnMut(&'static str)) -> Result<()> {
        self.exercise(super::silence::Signal::Silent, progress, || Ok(()))
    }

    /// Ask for the existing provider's disconnect only after sustained silent
    /// refills. Require a loss *during* rendering, one Stop, two refusals and
    /// an independently confirmed empty topology after the WTS transition.
    /// The caller bounds both local rendezvous. No device is opened again.
    pub fn exercise_interruption(
        self,
        publish: impl FnOnce() -> bool,
        detached: impl FnOnce() -> bool,
    ) -> Result<InterruptedPlayback> {
        let mut publish = Some(publish);
        let mut started = None;
        let mut offered = None;
        let mut last_write = None;
        let mut stopped = None;
        let mut interrupted = false;
        let mut draining = false;
        let result = self.exercise(
            super::silence::Signal::Interrupt(&self.events),
            |stage| {
                let now = Instant::now();
                match stage {
                    "render" => started = Some(now),
                    "filled" => {
                        last_write = Some(now);
                        if let Some(start) = started
                            && now.duration_since(start) >= Duration::from_millis(850)
                            && let Some(send) = publish.take()
                            && send()
                        {
                            offered = Some(now);
                        }
                    }
                    "drain" => draining = true,
                    "stop" => stopped = Some(now),
                    "interrupted" => interrupted = true,
                    _ => {}
                }
            },
            || Ok(()),
        );
        let (Some(started), Some(offered), Some(last_write), Some(stopped)) =
            (started, offered, last_write, stopped)
        else {
            bail!("incomplete interruption markers");
        };
        ensure!(
            result.is_err()
                && interrupted
                && !draining
                && last_write > offered
                && stopped.saturating_duration_since(last_write) <= Duration::from_millis(250)
                && stopped.saturating_duration_since(started) < Duration::from_secs(2),
            "loss during rendering unconfirmed"
        );
        ensure!(detached(), "disconnect observation missing");
        ensure!(
            observe_retirement(&self.events, || self.recheck(), read_snapshot)?,
            "endpoint notification missing"
        );
        Ok(InterruptedPlayback {
            started,
            offered,
            last_write,
            stopped,
        })
    }

    /// Diagnostic-only, audible opt-in. The console must already be watching
    /// the dedicated speaker route. Play a single fixed 300 ms burst only
    /// after a silent control and fresh console approval on the same link.
    pub fn exercise_tone(
        &self,
        progress: impl FnMut(&'static str),
        console: impl Fn() -> Result<()>,
        permit: impl Fn() -> Result<bool>,
        observe_peak: impl Fn(f32),
    ) -> Result<()> {
        self.exercise(
            super::silence::Signal::Tone(&permit, &observe_peak),
            progress,
            console,
        )
    }

    fn exercise(
        &self,
        signal: super::silence::Signal<'_>,
        progress: impl FnMut(&'static str),
        console: impl Fn() -> Result<()>,
    ) -> Result<()> {
        self.recheck()?;
        ensure!(matches!(self.worker, SettingsWorker::Diagnostic(_)));
        let id = self
            .state
            .borrow()
            .pinned
            .as_ref()
            .map(|device| device.endpoint_id.clone())
            .ok_or_else(|| anyhow::anyhow!("missing pinned child output"))?;
        super::silence::exercise(&id, signal, progress, || {
            self.recheck()?;
            console()
        })
    }

    /// Fixed local stage only, never OS text, identifiers or paths.
    pub fn exercise_refusal(error: &anyhow::Error) -> &'static str {
        super::silence::stage(error)
    }

    /// Only meaningful while the diagnostic watch passes each recheck.
    pub fn observing_audio_off(&self) -> bool {
        self.state.borrow().observing_audio_off()
    }

    /// Consume the original diagnostic render pin after the observer sees a
    /// provider disconnect. Return whether the subscription reported a change
    /// before the first refusal. A logon/desktop failure by itself is not a
    /// device event. Neither this result nor a new inventory can revive a pin.
    pub fn inspect_render_retirement(self) -> Result<bool> {
        ensure!(
            self.owner == std::thread::current().id()
                && matches!(self.worker, SettingsWorker::Diagnostic(_)),
            "expected the diagnostic audio observer"
        );
        {
            let state = self.state.borrow();
            ensure!(
                state.mode == Mode::Render && !state.is_invalid() && state.events() == 0,
                "expected a current diagnostic render pin"
            );
        }
        observe_retirement(&self.events, || self.recheck(), read_snapshot)
    }

    fn acquire_mode(worker: SettingsWorker, mode: Mode) -> Result<Self> {
        worker.recheck()?;
        let _com = ComGuard::new()?;
        let events = Arc::new(AtomicU64::new(0));
        let wake_events = Arc::clone(&events);
        let watch = EndpointWatch::new_filtered(
            Arc::new(move || {
                wake_events.fetch_add(1, Ordering::SeqCst);
            }),
            NotifyFilter::All,
        )?;
        let state = run_acquire(mode, &events, || worker.recheck(), read_snapshot)?;
        Ok(Self {
            owner: std::thread::current().id(),
            worker,
            state: RefCell::new(state),
            events,
            _watch: watch,
            _com,
            _not_send: PhantomData,
        })
    }

    /// Fast rejection between full heartbeat checks on the worker thread.
    /// A quiet notification counter alone cannot prove a safe endpoint.
    pub(crate) fn unchanged(&self) -> bool {
        pin_unchanged(
            self.worker.role(),
            WatchRole::VerifiedFeed,
            self.owner,
            std::thread::current().id(),
            &self.events,
            &self.state,
        )
    }

    /// Fast read-only notification check for an active audio-off diagnostic
    /// watch on its acquiring thread. Intended only to bracket fresh full
    /// [`Self::recheck`] calls; a quiet notification counter never proves
    /// audio state or grants authority.
    pub fn diagnostic_unchanged(&self) -> bool {
        pin_unchanged(
            self.worker.role(),
            WatchRole::Diagnostic,
            self.owner,
            std::thread::current().id(),
            &self.events,
            &self.state,
        )
    }

    /// Compare the single output in the independent diagnostic inventory
    /// with the endpoint under observation. A missing, ambiguous or different
    /// output invalidates the watch even when no notification has arrived yet.
    /// The caller can still report the inventory that exposed the mismatch.
    pub fn observe_inventory_render(&self, id: Option<&str>) {
        self.state.borrow_mut().observe_inventory_render(id);
    }

    /// Re-verify the limited RDP worker and confirm that the requested
    /// playback topology, absent capture state, and notification watch remain
    /// unchanged since [`Self::acquire`]. Any notification, drift, worker
    /// failure, query uncertainty, or wrong-thread call permanently
    /// invalidates this pin.
    pub fn recheck(&self) -> Result<()> {
        let mut state = self.state.borrow_mut();
        run_recheck(
            self.owner,
            std::thread::current().id(),
            &mut state,
            &self.events,
            || self.worker.recheck(),
            read_snapshot,
        )
    }
}

#[derive(Clone, PartialEq, Eq)]
enum DefaultQuery {
    Present(String),
    Absent,
    Error,
}

#[derive(Clone, PartialEq, Eq)]
struct ChildDirectionSnapshot {
    endpoints: Vec<DeviceRecord>,
    defaults: [DefaultQuery; 3],
}

#[derive(Clone, PartialEq, Eq)]
struct ChildSnapshot {
    render: ChildDirectionSnapshot,
    capture: ChildDirectionSnapshot,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Observe,
    Render,
    Off,
}

impl Mode {
    fn pin(self, snapshot: &ChildSnapshot) -> Result<Option<PinnedDevice>> {
        match self {
            Self::Observe => anyhow::bail!("missing initial playback observation"),
            Self::Render => resolve(snapshot).map(Some),
            Self::Off => {
                for direction in [&snapshot.render, &snapshot.capture] {
                    ensure!(
                        direction.endpoints.is_empty()
                            && direction
                                .defaults
                                .iter()
                                .all(|role| *role == DefaultQuery::Absent),
                        "cannot verify that workstation audio remains off"
                    );
                }
                Ok(None)
            }
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct ChildPinCore {
    baseline: ChildSnapshot,
    mode: Mode,
    pinned: Option<PinnedDevice>,
    events: u64,
    invalid: bool,
}

impl ChildPinCore {
    fn new(mode: Mode, baseline: ChildSnapshot, events: u64) -> Result<Self> {
        let mode = match mode {
            Mode::Observe if baseline.render.endpoints.is_empty() => Mode::Off,
            Mode::Observe => Mode::Render,
            specified => specified,
        };
        let pinned = mode.pin(&baseline)?;
        Ok(Self {
            baseline,
            mode,
            pinned,
            events,
            invalid: false,
        })
    }

    fn events(&self) -> u64 {
        self.events
    }

    fn is_invalid(&self) -> bool {
        self.invalid
    }

    fn observing_audio_off(&self) -> bool {
        !self.invalid && self.mode == Mode::Off
    }

    fn invalidate(&mut self) {
        self.invalid = true;
    }

    fn observe_inventory_render(&mut self, id: Option<&str>) {
        if !id
            .zip(self.pinned.as_ref())
            .is_some_and(|(id, pinned)| pinned.endpoint_id.eq_ignore_ascii_case(id))
        {
            self.invalidate();
        }
    }

    fn verify(&mut self, snapshot: &ChildSnapshot, events: u64) -> Result<()> {
        let result = (|| -> Result<()> {
            ensure!(
                !self.invalid,
                "workstation child audio pin is no longer valid"
            );
            ensure!(
                events == self.events,
                "audio topology notifications changed since the workstation child audio pin"
            );
            ensure!(
                snapshot == &self.baseline,
                "audio routing changed since the workstation child audio pin"
            );
            let current = self.mode.pin(snapshot)?;
            ensure!(
                current == self.pinned,
                "pinned child audio endpoint changed; the pin was not re-resolved"
            );
            Ok(())
        })();
        if result.is_err() {
            self.invalid = true;
        }
        result
    }
}

fn pin_unchanged(
    actual_role: WatchRole,
    expected_role: WatchRole,
    owner: ThreadId,
    current_thread: ThreadId,
    events: &AtomicU64,
    state: &RefCell<ChildPinCore>,
) -> bool {
    actual_role == expected_role
        && owner == current_thread
        && events.load(Ordering::SeqCst) == 0
        && state.try_borrow().is_ok_and(|state| {
            state.events() == 0
                && match expected_role {
                    WatchRole::VerifiedFeed => !state.is_invalid(),
                    WatchRole::Diagnostic => state.observing_audio_off(),
                }
        })
}

fn run_acquire(
    mode: Mode,
    events: &AtomicU64,
    mut recheck_worker: impl FnMut() -> Result<()>,
    read: impl FnMut() -> Result<ChildSnapshot>,
) -> Result<ChildPinCore> {
    // Any notification during registration or bracketing reads is a change.
    let baseline_events = 0;
    recheck_worker()?;
    let snapshot = stable_snapshot(events, baseline_events, read)?;
    let core = ChildPinCore::new(mode, snapshot, baseline_events)?;
    recheck_worker()?;
    ensure!(
        events.load(Ordering::SeqCst) == baseline_events,
        "audio topology changed during the workstation child audio check"
    );
    Ok(core)
}

fn run_recheck(
    owner: ThreadId,
    current_thread: ThreadId,
    state: &mut ChildPinCore,
    events: &AtomicU64,
    mut recheck_worker: impl FnMut() -> Result<()>,
    read: impl FnMut() -> Result<ChildSnapshot>,
) -> Result<()> {
    if current_thread != owner {
        state.invalidate();
        bail!("workstation child audio pin must be rechecked on its acquiring thread");
    }
    ensure!(
        !state.is_invalid(),
        "workstation child audio pin is no longer valid"
    );
    let result = (|| -> Result<()> {
        let expected_events = state.events();
        ensure!(
            events.load(Ordering::SeqCst) == expected_events,
            "audio topology notifications changed since the workstation child audio pin"
        );
        recheck_worker()?;
        let snapshot = stable_snapshot(events, expected_events, read)?;
        let observed_events = events.load(Ordering::SeqCst);
        state.verify(&snapshot, observed_events)?;
        recheck_worker()?;
        ensure!(
            events.load(Ordering::SeqCst) == expected_events,
            "audio topology changed during the workstation child audio recheck"
        );
        Ok(())
    })();
    if result.is_err() {
        state.invalidate();
    }
    result
}

fn observe_retirement(
    events: &AtomicU64,
    mut recheck: impl FnMut() -> Result<()>,
    read: impl FnMut() -> Result<ChildSnapshot>,
) -> Result<bool> {
    let before = events.load(Ordering::SeqCst);
    ensure!(
        recheck().is_err() && recheck().is_err(),
        "retired playback pin accepted"
    );
    // Both complete inventories must agree, including all six default roles.
    Mode::Off.pin(&stable_snapshot(events, before, read)?)?;
    Ok(before != 0)
}

fn stable_snapshot(
    events: &AtomicU64,
    expected: u64,
    mut read: impl FnMut() -> Result<ChildSnapshot>,
) -> Result<ChildSnapshot> {
    ensure!(
        events.load(Ordering::SeqCst) == expected,
        "audio topology notifications changed since the workstation child audio pin"
    );
    let first = read()?;
    ensure!(
        events.load(Ordering::SeqCst) == expected,
        "audio topology changed during the workstation child audio check"
    );
    let second = read()?;
    ensure!(
        events.load(Ordering::SeqCst) == expected,
        "audio topology changed during the workstation child audio check"
    );
    ensure!(
        first == second,
        "audio routing changed during the workstation child audio check"
    );
    Ok(first)
}

fn read_snapshot() -> Result<ChildSnapshot> {
    Ok(ChildSnapshot {
        render: read_direction(eRender)?,
        capture: read_direction(eCapture)?,
    })
}

fn read_direction(flow: EDataFlow) -> Result<ChildDirectionSnapshot> {
    let defaults_before = read_defaults(flow)?;
    let endpoints = read_endpoints(flow)?;
    let defaults_after = read_defaults(flow)?;
    ensure!(
        defaults_before == defaults_after,
        "audio routing changed during the workstation child audio check"
    );
    Ok(ChildDirectionSnapshot {
        endpoints,
        defaults: defaults_before,
    })
}

fn classify_default_error(code: HRESULT) -> DefaultQuery {
    if code == HRESULT::from_win32(ERROR_NOT_FOUND.0) {
        DefaultQuery::Absent
    } else {
        DefaultQuery::Error
    }
}

fn read_defaults(flow: EDataFlow) -> Result<[DefaultQuery; 3]> {
    let enumerator = policy::enumerator()?;
    let mut defaults = std::array::from_fn(|_| DefaultQuery::Error);
    for (slot, role) in defaults.iter_mut().zip(policy::ROLES) {
        // SAFETY: `enumerator` is a live COM interface on this COM-initialized
        // thread, and `GetDefaultAudioEndpoint` only reads the current default
        // endpoint without opening streams or modifying OS state.
        *slot = match unsafe { enumerator.GetDefaultAudioEndpoint(flow, role) } {
            Ok(device) => {
                // SAFETY: `device` is a live `IMMDevice` returned above.
                let state = unsafe { device.GetState() };
                // SAFETY: `device` is a live `IMMDevice` returned above.
                let id = unsafe { policy::device_id(&device) };
                match (state, id) {
                    (Ok(state), Ok(id)) if state.0 == DEVICE_STATE_ACTIVE.0 => {
                        DefaultQuery::Present(id)
                    }
                    _ => DefaultQuery::Error,
                }
            }
            Err(error) => classify_default_error(error.code()),
        };
    }
    Ok(defaults)
}

// Unlike the general settings inventory, playback-only pinning must
// distinguish an absent recording device from a failed default query.
pub(super) fn verified_defaults(flow: EDataFlow) -> Result<[Option<String>; 3]> {
    let defaults = read_defaults(flow)?;
    ensure!(
        !defaults.contains(&DefaultQuery::Error),
        "audio default query failed"
    );
    Ok(defaults.map(|slot| match slot {
        DefaultQuery::Present(id) => Some(id),
        DefaultQuery::Absent | DefaultQuery::Error => None,
    }))
}

fn nonempty_id(value: &str) -> Option<String> {
    nonempty_norm(value).filter(|id| !id.trim().is_empty())
}

fn resolve(snapshot: &ChildSnapshot) -> Result<PinnedDevice> {
    ensure!(
        snapshot.render.endpoints.len() == 1,
        "workstation child audio pin requires exactly one active playback endpoint"
    );
    let device = &snapshot.render.endpoints[0];
    let endpoint_id = nonempty_id(&device.endpoint_id).ok_or_else(|| {
        anyhow::anyhow!("workstation child audio pin requires a non-empty playback endpoint")
    })?;
    let container_id = match &device.container_id {
        Some(raw) => Some(nonempty_id(raw).ok_or_else(|| {
            anyhow::anyhow!("workstation child audio pin playback device identity is incomplete")
        })?),
        None => None,
    };
    for role in &snapshot.render.defaults {
        match role {
            DefaultQuery::Present(raw) => {
                let id = nonempty_id(raw).ok_or_else(|| {
                    anyhow::anyhow!(
                        "workstation child audio pin requires non-empty playback defaults"
                    )
                })?;
                ensure!(
                    id == endpoint_id,
                    "workstation child audio pin requires all three playback defaults to match the sole active endpoint"
                );
            }
            DefaultQuery::Absent => {
                bail!("workstation child audio pin requires all three playback default roles");
            }
            DefaultQuery::Error => {
                bail!("workstation child audio pin playback default query failed");
            }
        }
    }
    ensure!(
        snapshot.capture.endpoints.is_empty(),
        "workstation child audio pin requires no active capture endpoints"
    );
    for role in &snapshot.capture.defaults {
        match role {
            DefaultQuery::Absent => {}
            DefaultQuery::Present(_) => {
                bail!("workstation child audio pin requires no capture default endpoints");
            }
            DefaultQuery::Error => {
                bail!("workstation child audio pin capture default query failed");
            }
        }
    }
    Ok(PinnedDevice {
        endpoint_id,
        container_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL, E_INVALIDARG, S_OK};

    fn device_record(id: &str, container: Option<&str>) -> DeviceRecord {
        DeviceRecord {
            endpoint_id: id.into(),
            container_id: container.map(str::to_owned),
            name: "Remote Audio".into(),
            adapter: "Remote Audio".into(),
            virtual_hint: false,
        }
    }

    fn valid_snapshot() -> ChildSnapshot {
        ChildSnapshot {
            render: ChildDirectionSnapshot {
                endpoints: vec![device_record("child-render-1", Some("container-child-1"))],
                defaults: std::array::from_fn(|_| DefaultQuery::Present("child-render-1".into())),
            },
            capture: ChildDirectionSnapshot {
                endpoints: Vec::new(),
                defaults: std::array::from_fn(|_| DefaultQuery::Absent),
            },
        }
    }

    #[test]
    fn retired_render_requires_two_refusals_and_stable_absence_independent_of_notifications() {
        let mut off = valid_snapshot();
        off.render = off.capture.clone();
        let events = AtomicU64::new(0);
        let refused = || anyhow::bail!("unavailable");
        assert!(!observe_retirement(&events, refused, || Ok(off.clone())).unwrap());
        events.store(1, Ordering::SeqCst);
        let owner = std::thread::current().id();
        let mut core = ChildPinCore::new(Mode::Render, valid_snapshot(), 0).unwrap();
        assert!(
            observe_retirement(
                &events,
                || run_recheck(
                    owner,
                    owner,
                    &mut core,
                    &events,
                    || panic!("event precedes logon check"),
                    || panic!("retired pin cannot read")
                ),
                || Ok(off.clone())
            )
            .unwrap()
        );
        assert!(core.is_invalid());
        assert!(observe_retirement(&events, || Ok(()), || Ok(off.clone())).is_err());
        let mut n = 0;
        assert!(
            observe_retirement(
                &events,
                || {
                    n += 1;
                    ensure!(n > 1, "first refusal");
                    Ok(())
                },
                || Ok(off.clone())
            )
            .is_err()
        );
        assert!(observe_retirement(&events, refused, || Ok(valid_snapshot())).is_err());
        let mut ambiguous = off.clone();
        ambiguous.capture.defaults[1] = DefaultQuery::Error;
        assert!(observe_retirement(&events, refused, || Ok(ambiguous.clone())).is_err());
        assert!(
            observe_retirement(&events, refused, || {
                events.fetch_add(1, Ordering::SeqCst);
                Ok(off.clone())
            })
            .is_err()
        );
    }

    #[test]
    fn disabled_audio_rejects_all_devices_and_uncertain_defaults_without_switching_modes() {
        let mut off = valid_snapshot();
        off.render = off.capture.clone();
        let events = AtomicU64::new(0);
        let mut pin = run_acquire(Mode::Off, &events, || Ok(()), || Ok(off.clone())).unwrap();
        assert!(pin.verify(&off, 0).is_ok());
        let mut observed = ChildPinCore::new(Mode::Observe, off.clone(), 0).unwrap();
        assert!(observed.mode == Mode::Off);
        assert!(observed.verify(&valid_snapshot(), 0).is_err());
        assert!(observed.verify(&off, 0).is_err());
        let mut observed = ChildPinCore::new(Mode::Observe, valid_snapshot(), 0).unwrap();
        assert!(observed.mode == Mode::Render);
        assert!(observed.verify(&off, 0).is_err());
        let mut unknown = off.clone();
        unknown.capture.defaults[1] = DefaultQuery::Error;
        assert!(ChildPinCore::new(Mode::Observe, unknown, 0).is_err());
        assert!(ChildPinCore::new(Mode::Render, off.clone(), 0).is_err());
        assert!(ChildPinCore::new(Mode::Off, valid_snapshot(), 0).is_err());
        for capture in [false, true] {
            for index in 0..3 {
                for default in [
                    DefaultQuery::Error,
                    DefaultQuery::Present("unexpected".into()),
                ] {
                    let mut data = off.clone();
                    let dir = if capture {
                        &mut data.capture
                    } else {
                        &mut data.render
                    };
                    dir.defaults[index] = default;
                    assert!(ChildPinCore::new(Mode::Off, data, 0).is_err());
                }
            }
            let mut data = off.clone();
            let dir = if capture {
                &mut data.capture
            } else {
                &mut data.render
            };
            dir.endpoints.push(device_record("unexpected", None));
            assert!(ChildPinCore::new(Mode::Off, data.clone(), 0).is_err());
            let mut current = pin.clone();
            assert!(current.verify(&data, 0).is_err());
            assert!(current.verify(&off, 0).is_err());
        }
        assert!(pin.verify(&off, 1).is_err());
        assert!(pin.verify(&off, 0).is_err());
    }

    #[test]
    fn accepts_single_render_endpoint_with_matching_defaults_and_absent_capture() {
        let base = valid_snapshot();
        let mut core = ChildPinCore::new(Mode::Render, base.clone(), 0).unwrap();
        assert!(core.verify(&base, 0).is_ok());
        assert!(core.verify(&base, 0).is_ok());

        // Case-insensitive exact ID matching follows Windows endpoint ID semantics.
        let mut mixed_case = base.clone();
        mixed_case.render.defaults[0] = DefaultQuery::Present("CHILD-RENDER-1".into());
        mixed_case.render.defaults[2] = DefaultQuery::Present("Child-Render-1".into());
        assert!(resolve(&mixed_case).is_ok());

        // Container ID is optional when Windows does not expose one, while the
        // exact endpoint identity remains required.
        let mut no_container = base.clone();
        no_container.render.endpoints[0].container_id = None;
        assert!(resolve(&no_container).is_ok());

        let events = AtomicU64::new(0);
        let mut worker_checks = 0;
        let mut reads = 0;
        let mut pin = run_acquire(
            Mode::Render,
            &events,
            || {
                worker_checks += 1;
                Ok(())
            },
            || {
                reads += 1;
                Ok(base.clone())
            },
        )
        .unwrap();
        assert_eq!(worker_checks, 2);
        assert_eq!(reads, 2);

        let owner = std::thread::current().id();
        assert!(
            run_recheck(
                owner,
                owner,
                &mut pin,
                &events,
                || {
                    worker_checks += 1;
                    Ok(())
                },
                || {
                    reads += 1;
                    Ok(base.clone())
                },
            )
            .is_ok()
        );
        assert_eq!(worker_checks, 4);
        assert_eq!(reads, 4);
    }

    #[test]
    fn an_intervening_inventory_cannot_substitute_a_different_endpoint() {
        let baseline = valid_snapshot();
        let mut core = ChildPinCore::new(Mode::Render, baseline.clone(), 0).unwrap();
        core.observe_inventory_render(Some("CHILD-RENDER-1"));
        core.verify(&baseline, 0).unwrap();
        for id in [None, Some(""), Some("another-render")] {
            let mut observed = core.clone();
            observed.observe_inventory_render(id);
            observed.observe_inventory_render(Some("child-render-1"));
            assert!(observed.verify(&baseline, 0).is_err());
            assert!(observed.is_invalid());
        }
    }

    #[test]
    fn default_error_classification_distinguishes_not_found_from_errors() {
        assert!(
            classify_default_error(HRESULT::from_win32(ERROR_NOT_FOUND.0)) == DefaultQuery::Absent
        );
        for code in [E_ACCESSDENIED, E_FAIL, E_INVALIDARG, S_OK] {
            assert!(classify_default_error(code) == DefaultQuery::Error);
        }
    }

    #[test]
    fn rejects_missing_extra_empty_or_capture_devices() {
        let base = valid_snapshot();

        let mut no_render = base.clone();
        no_render.render.endpoints.clear();
        assert!(resolve(&no_render).is_err());

        let mut extra_render = base.clone();
        extra_render
            .render
            .endpoints
            .push(device_record("child-render-2", Some("container-child-2")));
        assert!(resolve(&extra_render).is_err());

        for bad_id in ["", "   "] {
            let mut empty_id = base.clone();
            empty_id.render.endpoints[0].endpoint_id = bad_id.into();
            empty_id.render.defaults =
                std::array::from_fn(|_| DefaultQuery::Present(bad_id.into()));
            assert!(resolve(&empty_id).is_err());

            let mut empty_container = base.clone();
            empty_container.render.endpoints[0].container_id = Some(bad_id.into());
            assert!(resolve(&empty_container).is_err());
        }

        let mut extra_capture = base.clone();
        extra_capture
            .capture
            .endpoints
            .push(device_record("child-capture-1", None));
        assert!(resolve(&extra_capture).is_err());
    }

    #[test]
    fn rejects_unknown_missing_present_or_errored_defaults() {
        let base = valid_snapshot();
        for role in 0..3 {
            for bad_render in [
                DefaultQuery::Absent,
                DefaultQuery::Error,
                DefaultQuery::Present(String::new()),
                DefaultQuery::Present("   ".into()),
                DefaultQuery::Present("unknown-render".into()),
            ] {
                let mut snapshot = base.clone();
                snapshot.render.defaults[role] = bad_render;
                assert!(resolve(&snapshot).is_err());
            }

            for bad_capture in [
                DefaultQuery::Present("unknown-capture".into()),
                DefaultQuery::Present(String::new()),
                DefaultQuery::Error,
            ] {
                let mut snapshot = base.clone();
                snapshot.capture.defaults[role] = bad_capture;
                assert!(resolve(&snapshot).is_err());
            }
        }
    }

    #[test]
    fn drift_in_identity_metadata_devices_or_defaults_invalidates_and_is_sticky() {
        let base = valid_snapshot();

        // A valid replacement endpoint must never be silently re-selected.
        let mut replaced = base.clone();
        replaced.render.endpoints[0].endpoint_id = "child-render-2".into();
        replaced.render.defaults =
            std::array::from_fn(|_| DefaultQuery::Present("child-render-2".into()));
        assert!(resolve(&replaced).is_ok());
        let mut pin = ChildPinCore::new(Mode::Render, base.clone(), 0).unwrap();
        assert!(pin.verify(&replaced, 0).is_err());
        assert!(pin.verify(&base, 0).is_err());

        // Container appearing where none was observed is uncertainty.
        let mut no_container = base.clone();
        no_container.render.endpoints[0].container_id = None;
        let mut appeared = no_container.clone();
        appeared.render.endpoints[0].container_id = Some("container-new".into());
        let mut pin = ChildPinCore::new(Mode::Render, no_container.clone(), 0).unwrap();
        assert!(pin.verify(&appeared, 0).is_err());
        assert!(pin.verify(&no_container, 0).is_err());

        let mutations: [fn(&mut ChildSnapshot); 10] = [
            |s| s.render.endpoints[0].container_id = Some("other-container".into()),
            |s| s.render.endpoints[0].container_id = None,
            |s| s.render.endpoints[0].name = "Different Sink".into(),
            |s| s.render.endpoints[0].adapter = "Different Adapter".into(),
            |s| s.render.endpoints.push(device_record("extra-render", None)),
            |s| s.render.endpoints.clear(),
            |s| s.render.defaults[1] = DefaultQuery::Present("other-render".into()),
            |s| s.render.defaults[2] = DefaultQuery::Absent,
            |s| {
                s.capture
                    .endpoints
                    .push(device_record("extra-capture", None))
            },
            |s| s.capture.defaults[0] = DefaultQuery::Error,
        ];
        for mutate in mutations {
            let mut changed = base.clone();
            mutate(&mut changed);
            let mut pin = ChildPinCore::new(Mode::Render, base.clone(), 0).unwrap();
            assert!(pin.verify(&changed, 0).is_err());
            assert!(
                pin.verify(&base, 0).is_err(),
                "restoring the baseline must not revive an invalidated pin"
            );
        }
    }

    #[test]
    fn temporary_notifications_and_read_drift_invalidate_and_stay_sticky() {
        let base = valid_snapshot();
        let mut pin = ChildPinCore::new(Mode::Render, base.clone(), 4).unwrap();
        assert!(pin.verify(&base, 5).is_err());
        assert!(pin.verify(&base, 4).is_err());

        // Event arriving between the two bracketing reads rejects the snapshot.
        let events = AtomicU64::new(0);
        let mut reads = 0;
        let between_reads = stable_snapshot(&events, 0, || {
            reads += 1;
            if reads == 1 {
                events.fetch_add(1, Ordering::SeqCst);
            }
            Ok(base.clone())
        });
        assert!(between_reads.is_err());
        assert_eq!(reads, 1);

        // Event arriving during the second read rejects the snapshot.
        let events = AtomicU64::new(0);
        let mut reads = 0;
        let during_second = stable_snapshot(&events, 0, || {
            reads += 1;
            if reads == 2 {
                events.fetch_add(1, Ordering::SeqCst);
            }
            Ok(base.clone())
        });
        assert!(during_second.is_err());

        // Mismatch between first and second read rejects the snapshot.
        let events = AtomicU64::new(0);
        let mut reads = 0;
        let transient_flip = stable_snapshot(&events, 0, || {
            reads += 1;
            let mut snapshot = base.clone();
            if reads == 2 {
                snapshot.capture.defaults[2] = DefaultQuery::Present("transient-mic".into());
            }
            Ok(snapshot)
        });
        assert!(transient_flip.is_err());

        // Event arriving during the post-read worker recheck fails acquire.
        let events = AtomicU64::new(0);
        let mut worker_calls = 0;
        let late_event = run_acquire(
            Mode::Render,
            &events,
            || {
                worker_calls += 1;
                if worker_calls == 2 {
                    events.fetch_add(1, Ordering::SeqCst);
                }
                Ok(())
            },
            || Ok(base.clone()),
        );
        assert!(late_event.is_err());
    }

    #[test]
    fn worker_failure_read_error_or_wrong_thread_permanently_invalidates() {
        let base = valid_snapshot();
        let owner = std::thread::current().id();
        let other = std::thread::spawn(|| std::thread::current().id())
            .join()
            .unwrap();
        let events = AtomicU64::new(0);

        // Pre-read and post-read worker failures both fail acquire.
        assert!(
            run_acquire(
                Mode::Render,
                &events,
                || bail!("worker lost"),
                || Ok(base.clone())
            )
            .is_err()
        );
        let mut calls = 0;
        assert!(
            run_acquire(
                Mode::Render,
                &events,
                || {
                    calls += 1;
                    if calls == 2 {
                        bail!("worker disconnected");
                    }
                    Ok(())
                },
                || Ok(base.clone()),
            )
            .is_err()
        );

        // Pre-read worker failure during recheck is sticky.
        let mut pin = ChildPinCore::new(Mode::Render, base.clone(), 0).unwrap();
        assert!(
            run_recheck(
                owner,
                owner,
                &mut pin,
                &events,
                || bail!("worker desktop lost"),
                || Ok(base.clone()),
            )
            .is_err()
        );
        assert!(
            run_recheck(
                owner,
                owner,
                &mut pin,
                &events,
                || Ok(()),
                || Ok(base.clone())
            )
            .is_err()
        );

        // Post-read worker failure during recheck is sticky.
        let mut pin = ChildPinCore::new(Mode::Render, base.clone(), 0).unwrap();
        let mut calls = 0;
        assert!(
            run_recheck(
                owner,
                owner,
                &mut pin,
                &events,
                || {
                    calls += 1;
                    if calls == 2 {
                        bail!("worker session lost");
                    }
                    Ok(())
                },
                || Ok(base.clone()),
            )
            .is_err()
        );
        assert!(
            run_recheck(
                owner,
                owner,
                &mut pin,
                &events,
                || Ok(()),
                || Ok(base.clone())
            )
            .is_err()
        );

        // Read uncertainty during recheck is sticky.
        let mut pin = ChildPinCore::new(Mode::Render, base.clone(), 0).unwrap();
        assert!(
            run_recheck(
                owner,
                owner,
                &mut pin,
                &events,
                || Ok(()),
                || bail!("audio query failed"),
            )
            .is_err()
        );
        assert!(
            run_recheck(
                owner,
                owner,
                &mut pin,
                &events,
                || Ok(()),
                || Ok(base.clone())
            )
            .is_err()
        );

        // Wrong-thread recheck permanently invalidates even back on the owner thread.
        let mut pin = ChildPinCore::new(Mode::Render, base.clone(), 0).unwrap();
        assert!(
            run_recheck(
                owner,
                other,
                &mut pin,
                &events,
                || Ok(()),
                || Ok(base.clone())
            )
            .is_err()
        );
        assert!(
            run_recheck(
                owner,
                owner,
                &mut pin,
                &events,
                || Ok(()),
                || Ok(base.clone())
            )
            .is_err()
        );
    }

    fn off_snapshot() -> ChildSnapshot {
        let mut off = valid_snapshot();
        off.render = off.capture.clone();
        off
    }

    #[test]
    fn only_a_quiet_diagnostic_audio_off_pin_can_guard_an_exercise() {
        use WatchRole::{Diagnostic, VerifiedFeed};
        let owner = std::thread::current().id();
        let other = std::thread::spawn(|| std::thread::current().id())
            .join()
            .unwrap();
        let events = AtomicU64::new(0);
        for (mode, sample, off) in [
            (Mode::Off, off_snapshot(), true),
            (Mode::Observe, off_snapshot(), true),
            (Mode::Observe, valid_snapshot(), false),
            (Mode::Render, valid_snapshot(), false),
        ] {
            let state = RefCell::new(ChildPinCore::new(mode, sample, 0).unwrap());
            let check = |actual, expected, thread| {
                pin_unchanged(actual, expected, owner, thread, &events, &state)
            };
            assert_eq!(check(Diagnostic, Diagnostic, owner), off);
            assert!(check(VerifiedFeed, VerifiedFeed, owner));
            assert!(!check(Diagnostic, VerifiedFeed, owner));
            assert!(!check(VerifiedFeed, Diagnostic, owner));
            for role in [Diagnostic, VerifiedFeed] {
                assert!(!check(role, role, other));
                events.store(1, Ordering::SeqCst);
                assert!(!check(role, role, owner));
                events.store(0, Ordering::SeqCst);
                let _guard = state.borrow_mut();
                assert!(!check(role, role, owner));
            }
            state.borrow_mut().invalidate();
            assert!(!check(VerifiedFeed, VerifiedFeed, owner));
            assert!(!check(Diagnostic, Diagnostic, owner));
        }
    }

    #[test]
    fn prior_audio_events_cannot_be_a_new_quiet_baseline() {
        let owner = std::thread::current().id();
        let state = RefCell::new(ChildPinCore::new(Mode::Off, off_snapshot(), 1).unwrap());
        for role in [WatchRole::VerifiedFeed, WatchRole::Diagnostic] {
            assert!(!pin_unchanged(
                role,
                role,
                owner,
                owner,
                &AtomicU64::new(0),
                &state
            ));
        }
    }
}
