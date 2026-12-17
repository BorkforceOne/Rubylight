//! Application video for an approved process in the limited child worker.
//! The worker resolves a saved reference to one verified top-level window.
//! Only worker-local approvals may be claimed over the private media pipe.

pub mod approval;
mod game_audio;
pub mod games;
pub mod listener;
pub mod recovery;
pub mod runtime;
pub mod services;
pub mod worker;
pub use runtime::WorkstationRuntime;
pub(crate) mod local;

use anyhow::{Result, ensure};
use butterpollo_config::config::Config;
use butterpollo_media_policy::{rtsp::Negotiated, workstation::app_video::AppVideo};
use butterpollo_session::workstation::{
    game::audio,
    presentation::{
        bridge::{Applications, ApprovalScope, Selection},
        feed::{
            InputTarget, Output, StreamFormat, TargetObservation, TargetPin, WindowSource,
            video::{Topology, WindowFormat},
        },
    },
    provider::ProviderError,
    supervisor::{Application, LaunchBackend, MAX_APPLICATIONS},
};
use butterpollo_win_graphics::{
    capture::{ExactWindow, GpuImage},
    encoder::{Encoded, Encoder, Unit},
};
use butterpollo_win_io::workstation::{
    identity::{
        ApprovedExecutable, BoundProcess, BoundWindow, ChildDisplayPin, PreparedApplication,
        WorkerIdentity,
    },
    supervisor::WindowFactory,
};
use std::{cell::Cell, collections::BTreeMap, rc::Rc, sync::Arc, time::Instant};

/// The installed helper starts empty. Only a trusted local launcher may
/// register a pinned instance and its negotiated encoder configuration.
struct Running {
    process: BoundProcess,
    negotiated: Negotiated,
    config: Config,
}

struct LocalApp {
    executable: ApprovedExecutable,
    withdrawn: Cell<bool>,
    negotiated: Negotiated,
    config: Config,
}

pub struct Reservation {
    approval: Rc<LocalApp>,
    application: Application,
    generation: u64,
    instance: PreparedApplication,
}

#[derive(Default)]
pub struct WindowOffers {
    running: Applications<Running, (BoundWindow, Negotiated, Config)>,
    approved: BTreeMap<u64, Rc<LocalApp>>,
    game: Option<Rc<game_audio::Route>>,
    local: services::child::Local,
}

fn validate_format(negotiated: &Negotiated) -> Result<()> {
    negotiated.validate()?;
    ensure!(
        negotiated.whole_frames && negotiated.codec <= 2,
        "workstation windows need whole H.264, HEVC or AV1 pictures"
    );
    Ok(())
}

impl WindowOffers {
    /// Only a dedicated game worker performs this check. Recheck before
    /// preparing, resuming the suspended game and selecting it on reconnect.
    /// No device is assigned or redirected by this observation.
    fn check_game_before_launch(&self, app: u64) -> Result<(), ProviderError> {
        if let Some(game) = &self.game {
            game.check_devices(app)
                .map_err(|_| ProviderError::Unavailable)?;
        }
        Ok(())
    }

    fn prune_exited(&mut self) {
        self.running
            .prune_exited(|running| matches!(running.process.exited(), Ok(true)));
        // A revoked executable can still be running. Hold its file identity
        // until exit so it cannot be approved again under a second ID.
        self.approved
            .retain(|id, app| !app.withdrawn.get() || self.running.target(*id).is_some());
    }

    /// Local provisioning only. No path, command, argument or working
    /// directory can be supplied by a paired device or saved workspace.
    pub fn approve_desktop_app(
        &mut self,
        application_id: u64,
        executable: ApprovedExecutable,
        negotiated: Negotiated,
        config: Config,
    ) -> Result<()> {
        validate_format(&negotiated)?;
        if let Some(game) = &self.game {
            game.check(application_id)?;
        }
        self.prune_exited();
        ensure!(
            application_id != 0
                && self.approved.len() < MAX_APPLICATIONS
                && !self.approved.contains_key(&application_id)
                && self
                    .approved
                    .values()
                    .all(|other| !other.executable.same_file(&executable))
                && self.running.target(application_id).is_none(),
            "application approval unavailable"
        );
        self.approved.insert(
            application_id,
            Rc::new(LocalApp {
                executable,
                withdrawn: Cell::new(false),
                negotiated,
                config,
            }),
        );
        Ok(())
    }

    pub fn register(
        &mut self,
        worker: &WorkerIdentity,
        generation: u64,
        application: Application,
        process: BoundProcess,
        negotiated: Negotiated,
        config: Config,
    ) -> Result<()> {
        if let Some(game) = &self.game {
            game.check(application.id)?;
            ensure!(
                self.approved.contains_key(&application.id) && application.reopen.is_none(),
                "game approval unavailable"
            );
        }
        if let Some(approval) = self.approved.get(&application.id) {
            ensure!(!approval.withdrawn.get(), "application approval withdrawn");
            approval.executable.verify_instance(&process)?;
        }
        worker.recheck_process(&process)?;
        validate_format(&negotiated)?;
        self.running
            .register(
                generation,
                application,
                process.pid(),
                Running {
                    process,
                    negotiated,
                    config,
                },
            )
            .map_err(|_| anyhow::anyhow!("window approval unavailable"))
    }

    pub fn remove(&mut self, application_id: u64) {
        if let Some(approval) = self.approved.get(&application_id) {
            approval.withdrawn.set(true);
        }
        self.running.withdraw(application_id);
        self.prune_exited();
    }
}

impl LaunchBackend<WorkerIdentity> for WindowOffers {
    type Prepared = Reservation;

    fn prepare(
        &mut self,
        worker: &WorkerIdentity,
        generation: u64,
        application: Application,
    ) -> Result<Reservation, ProviderError> {
        self.check_game_before_launch(application.id)?;
        self.prune_exited();
        let approval = self
            .approved
            .get(&application.id)
            .filter(|app| !app.withdrawn.get() && generation != 0 && application.reopen.is_none())
            .ok_or(ProviderError::Unavailable)?
            .clone();
        if self.running.target(application.id).is_some() {
            return Err(ProviderError::Unavailable);
        }
        let instance = worker
            .prepare_application(&approval.executable)
            .map_err(|_| ProviderError::Unavailable)?;
        Ok(Reservation {
            approval,
            application,
            generation,
            instance,
        })
    }

    fn start(
        &mut self,
        worker: &WorkerIdentity,
        reservation: Reservation,
        until: Instant,
    ) -> Result<(), ProviderError> {
        let Reservation {
            approval,
            application,
            generation,
            instance,
        } = reservation;
        if !self
            .approved
            .get(&application.id)
            .is_some_and(|now| !now.withdrawn.get() && Rc::ptr_eq(now, &approval))
        {
            return Err(ProviderError::Unavailable);
        }
        // Reserve the PID and app slot while the thread is suspended. Only
        // this worker loop can service a selection after the start returns.
        self.register(
            worker,
            generation,
            application,
            instance.process().clone(),
            approval.negotiated.clone(),
            approval.config.clone(),
        )
        .map_err(|_| ProviderError::Unavailable)?;
        if self.check_game_before_launch(application.id).is_err() || instance.start(until).is_err()
        {
            self.running.withdraw(application.id);
            return Err(ProviderError::Unavailable);
        }
        Ok(())
    }
}

impl WindowFactory for WindowOffers {
    type Source = WindowVideo;
    fn approve(&mut self, id: u64, image: ApprovedExecutable, video: AppVideo) -> Result<()> {
        let (negotiated, config) = video.expand()?;
        self.approve_desktop_app(id, image, negotiated, config)?;
        self.local.first.get_or_insert(id);
        Ok(())
    }

    fn withdraw(&mut self, id: u64) {
        self.remove(id);
    }

    fn prove_capture(&self, w: &WorkerIdentity, hwnd: usize, size: (u32, u32)) -> Result<()> {
        self.prove(w, hwnd, size)
    }
    fn first(
        &mut self,
        w: &WorkerIdentity,
        generation: u64,
        allowed: &dyn Fn() -> bool,
    ) -> Result<()> {
        self.first_picture(w, generation, allowed)
    }
    fn inventory(
        &mut self,
        w: &WorkerIdentity,
    ) -> Result<Vec<butterpollo_win_io::workstation::supervisor::service::Process>> {
        self.processes(w)
    }
    fn dispatch(
        &mut self,
        w: &WorkerIdentity,
        op: butterpollo_win_io::workstation::supervisor::service::Operation,
        allowed: &dyn Fn() -> bool,
    ) -> Result<butterpollo_win_io::workstation::supervisor::service::Answer> {
        self.work_command(w, op, allowed)
    }
    fn release(&mut self, media: bool) -> Result<()> {
        self.stop_routes(media)
    }
    fn check_input(&mut self) -> Result<()> {
        self.check_held()
    }
    fn clear(&mut self) {
        self.local = Default::default();
        self.running.clear();
        self.approved.clear();
    }

    fn select(
        &mut self,
        worker: &WorkerIdentity,
        generation: u64,
        scope: ApprovalScope,
        application: Application,
    ) -> Result<Selection, ProviderError> {
        self.check_game_before_launch(application.id)?;
        self.running
            .select(generation, scope, application, |target| {
                let pin = worker
                    .application_window(&target.process)
                    .map_err(|_| ProviderError::Unavailable)?;
                Ok((pin, target.negotiated.clone(), target.config.clone()))
            })
    }

    fn claim(
        &mut self,
        worker: &WorkerIdentity,
        selection: Selection,
    ) -> Result<WindowVideo, ProviderError> {
        let (lease, (pin, negotiated, config)) = self.running.claim(selection)?;
        pin.recheck_application(worker)
            .map_err(|_| ProviderError::Unavailable)?;
        // Selection and capture are separate worker requests. Recheck after
        // consuming the offer so failure also retires the delayed selection.
        let sound = self
            .game
            .as_ref()
            .map(|route| game_audio::Playback::new(route.clone()))
            .transpose()
            .map_err(|_| ProviderError::Unavailable)?;
        let target = Rc::new(pin);
        let pin = target.clone();
        let capture = ExactWindow::open(
            pin.handle(),
            pin.pid(),
            pin.size(),
            negotiated.hdr,
            &config,
            move || {
                lease
                    .recheck()
                    .map_err(|_| anyhow::anyhow!("application approval expired"))?;
                pin.recheck()
            },
        )
        .map_err(|_| ProviderError::Unavailable)?;
        if let Some(id) = self.local.first
            && self
                .running
                .target(id)
                .is_some_and(|r| r.process.pid() == target.pid())
        {
            self.local.selected = Some(Rc::downgrade(&target));
        }
        Ok(WindowVideo {
            sound,
            displays: None,
            target,
            encoder: None,
            negotiated,
            config,
            capture,
        })
    }
}

/// One encoder and its exact WGC item, held on the worker thread.
pub struct WindowVideo {
    sound: Option<game_audio::Playback>,
    // Drop the hardware session before the capture's thread-local COM guard.
    encoder: Option<Encoder>,
    target: Rc<BoundWindow>,
    displays: Option<ChildDisplayPin>,
    negotiated: Negotiated,
    config: Config,
    capture: ExactWindow<'static>,
}

fn completion(
    encoder: &mut Encoder,
    mut units: Vec<Encoded>,
) -> Result<Output<Vec<u8>>, ProviderError> {
    if encoder.take_dropped() || encoder.device_removed().is_some() {
        return Err(ProviderError::Unavailable);
    }
    // A picture belongs to exactly one capture ticket. Never guess which
    // submission an extra, fragmented or delayed access unit came from.
    match (encoder.pending(), units.len()) {
        (true, 0) => Ok(Output::Pending),
        (false, 1) => {
            let mut data = units.pop().ok_or(ProviderError::Unavailable)?;
            if !matches!(data.unit, Unit::Whole) || data.framing.is_some() || data.bytes.is_empty()
            {
                return Err(ProviderError::Unavailable);
            }
            Ok(Output::Whole {
                independent: data.idr,
                data: std::mem::take(&mut data.bytes),
            })
        }
        _ => Err(ProviderError::Unavailable),
    }
}

impl WindowSource for WindowVideo {
    type Image = Arc<GpuImage>;
    type Encoded = Vec<u8>;

    fn stream_format(&self) -> Result<StreamFormat, ProviderError> {
        self.target
            .recheck()
            .map_err(|_| ProviderError::Unavailable)?;
        let window = WindowFormat::from_negotiated(
            &self.negotiated,
            self.target.client_origin(),
            self.target.size(),
            self.target.dpi(),
        )?;
        StreamFormat::new(
            self.negotiated.fps_millihz(),
            self.negotiated.bitrate_kbps,
            self.negotiated.yuv444 || self.negotiated.chroma_packing != 0,
        )?
        .with_window(window)
    }

    fn workspace_displays(&mut self) -> Result<Topology, ProviderError> {
        let pin = match &mut self.displays {
            Some(pin) => {
                pin.recheck(&self.target)
                    .map_err(|_| ProviderError::Unavailable)?;
                pin
            }
            None => self.displays.insert(
                ChildDisplayPin::acquire(&self.target).map_err(|_| ProviderError::Unavailable)?,
            ),
        };
        Ok(pin.topology().clone())
    }

    fn recheck(&mut self) -> Result<(), ProviderError> {
        if let Some(sound) = &self.sound {
            sound.recheck().map_err(|_| ProviderError::Unavailable)?;
        }
        self.capture
            .recheck()
            .map_err(|_| ProviderError::Unavailable)
    }

    fn game_audio(
        &mut self,
        format: audio::Format,
    ) -> Result<Option<audio::Packet>, ProviderError> {
        self.sound
            .as_mut()
            .ok_or(ProviderError::Unavailable)?
            .poll(&self.target, format)
            .map_err(|_| ProviderError::Unavailable)
    }

    fn open_input(
        &mut self,
    ) -> Result<
        Option<Box<dyn butterpollo_session::workstation::presentation::feed::input::Endpoint>>,
        ProviderError,
    > {
        if self.sound.is_some() {
            return Ok(None);
        }
        self.recheck()?;
        let endpoint = self
            .target
            .private_input()
            .map_err(|_| ProviderError::Unavailable)?;
        self.recheck()?;
        Ok(Some(Box::new(endpoint)))
    }

    fn observe_target(&mut self, target: InputTarget) -> Result<TargetObservation, ProviderError> {
        // The WGC item and the foreground check share the very same binding.
        // Losing focus alone must not end a background video feed.
        let matched = match target {
            InputTarget::Keyboard {} => self.target.check_keyboard_target(),
            InputTarget::Pointer { x, y } => self.target.check_pointer_target(x, y),
        };
        Ok(if matched.is_ok() {
            TargetObservation::Matched
        } else {
            TargetObservation::Unconfirmed
        })
    }

    fn pin_target(&mut self, target: InputTarget) -> Result<Option<TargetPin>, ProviderError> {
        let pin = match target {
            InputTarget::Keyboard {} => self.target.pin_keyboard_target(),
            InputTarget::Pointer { x, y } => self.target.pin_pointer_target(x, y),
        };
        // A focus miss refuses this action. A retired capture independently
        // fails the worker recheck even if the foreground later comes back.
        self.recheck()?;
        let Ok(pin) = pin else { return Ok(None) };
        Ok(Some(Box::new(move |next| match next {
            None => pin.recheck().is_ok(),
            Some(InputTarget::Pointer { x, y }) => pin.recheck_pointer(x, y).is_ok(),
            Some(InputTarget::Keyboard {}) => {
                matches!(target, InputTarget::Keyboard {}) && pin.recheck().is_ok()
            }
        })))
    }

    fn acquire(&mut self) -> Result<Option<(Instant, Self::Image)>, ProviderError> {
        let Some(image) = self
            .capture
            .next_gpu(0)
            .map_err(|_| ProviderError::Unavailable)?
        else {
            return Ok(None);
        };
        // 'captured' may be replaced by dequeue time on missing or stale
        // samples. Only the original Windows timestamp can fence a late join.
        let stamp = image.wgc_stamp.ok_or(ProviderError::Unavailable)?;
        Ok(Some((stamp, image)))
    }

    fn encode(
        &mut self,
        image: Self::Image,
        key: bool,
        bitrate_kbps: u32,
    ) -> Result<Output<Vec<u8>>, ProviderError> {
        if !(1..=self.negotiated.bitrate_kbps).contains(&bitrate_kbps) {
            return Err(ProviderError::failed(
                "window bitrate exceeds the stream budget",
            ));
        }
        if self.encoder.is_none() {
            self.encoder = Some(
                Encoder::new_gpu_options(&self.negotiated, &image, &self.config).map_err(|_| {
                    ProviderError::failed("window hardware encoder could not start")
                })?,
            );
        }
        self.recheck()?;
        let encoder = self.encoder.as_mut().ok_or(ProviderError::Unavailable)?;
        let units = encoder
            .encode_gpu(&image, key, bitrate_kbps)
            .map_err(|_| ProviderError::failed("window hardware encoding failed"))?;
        completion(encoder, units)
    }

    fn poll(&mut self) -> Result<Output<Vec<u8>>, ProviderError> {
        let encoder = self.encoder.as_mut().ok_or(ProviderError::Unavailable)?;
        let units = encoder.poll().map_err(|_| ProviderError::Unavailable)?;
        completion(encoder, units)
    }
}
