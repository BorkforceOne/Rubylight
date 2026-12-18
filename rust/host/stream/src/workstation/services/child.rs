//! Operations that need the owning capture thread, window registry and
//! encoder. Only the authenticated child service loop can invoke them.
use super::super::{CapturePin, LocalApp, Reservation, WindowOffers, completion};
use anyhow::{Context, Result, bail, ensure};
use butterpollo_config::config::Config;
use butterpollo_media_policy::rtsp::Negotiated;
use butterpollo_session::workstation::{
    presentation::feed::{Output, input::Event},
    supervisor::{Application, LaunchBackend},
};
use butterpollo_win_graphics::{capture::ExactWindow, encoder::Encoder};
use butterpollo_win_io::{
    audio::{Loopback, ProcessActivation},
    workstation::{
        identity::{BoundProcess, BoundWindow, WindowInput, WorkerIdentity},
        supervisor::service::{Answer, Operation, Process},
    },
};
use std::{
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(in crate::workstation) struct Local {
    pub first: Option<u64>,
    pub main: std::collections::BTreeMap<u64, usize>,
    pub selected: std::collections::BTreeMap<u64, Weak<CapturePin>>,
    pub video: Option<(Negotiated, Config)>,
    pub terminal: Option<u64>,
    pub shell: Option<BoundProcess>,
    input: Option<(u64, Weak<CapturePin>, WindowInput)>,
    audio: Option<(u64, PlaybackMix)>,
    started: bool,
    checked: Option<Instant>,
}
type PlaybackMix = std::collections::BTreeMap<u64, (BoundWindow, Capture)>;
enum Capture {
    Opening(ProcessActivation),
    Live(Box<Loopback>),
}

fn picture(mut capture: ExactWindow<'_>, n: &Negotiated, config: &Config) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(4);
    let frame = loop {
        ensure!(Instant::now() < until, "missing Work frame");
        if let Some(frame) = capture.next_gpu(0)? {
            break frame;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    ensure!(frame.wgc_stamp.is_some());
    let mut encoder = Encoder::new_gpu_options(n, &frame, config)?;
    let mut units = encoder.encode_gpu(&frame, true, n.bitrate_kbps)?;
    loop {
        capture.recheck()?;
        match completion(&mut encoder, units).map_err(|_| anyhow::anyhow!("Work encode refused"))? {
            Output::Whole { independent, data } => {
                ensure!(independent && !data.is_empty());
                return capture.recheck();
            }
            Output::Pending => {
                ensure!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(1));
                units = encoder.poll()?;
            }
        }
    }
}

impl WindowOffers {
    pub(super) fn initial_target(&self, w: &WorkerIdentity, id: u64) -> Result<BoundWindow> {
        let app = self
            .approved
            .get(&id)
            .filter(|a| !a.withdrawn.get())
            .context("approval missing")?;
        let running = self.running.target(id).context("application missing")?;
        w.recheck_process(&running.process)?;
        app.executable.verify_instance(&running.process)?;
        if self.local.terminal == Some(id) {
            w.terminal_window(
                &running.process,
                self.local.shell.as_ref().context("missing shell")?,
            )
        } else {
            let mut windows = w.application_windows(&running.process)?;
            let index = windows
                .iter()
                .position(|p| self.local.main.get(&id) == Some(&p.handle()))
                .unwrap_or(0);
            ensure!(!windows.is_empty());
            Ok(windows.swap_remove(index))
        }
    }
    pub(in crate::workstation) fn prove(
        &self,
        w: &WorkerIdentity,
        hwnd: usize,
        size: (u32, u32),
    ) -> Result<()> {
        let (n, c) = self
            .local
            .video
            .as_ref()
            .context("missing Work video configuration")?;
        let capture = ExactWindow::open(hwnd, std::process::id(), size, false, c, || w.recheck())?;
        picture(capture, n, c)
    }
    pub(in crate::workstation) fn first_picture(
        &mut self,
        w: &WorkerIdentity,
        generation: u64,
        allowed: &dyn Fn() -> bool,
    ) -> Result<()> {
        self.prune_exited();
        let id = self.local.first.context("missing initial app")?;
        let id = if self.local.started {
            let alternate = self.approved.keys().copied().find(|app| {
                self.local.terminal != Some(*app) && self.initial_target(w, *app).is_ok()
            });
            if alternate.is_none() && self.running.target(id).is_none() {
                self.local.started = false;
            }
            alternate.unwrap_or(id)
        } else {
            id
        };
        if !self.local.started {
            let pending = self
                .prepare(w, generation, Application { id, reopen: None })
                .map_err(|_| anyhow::anyhow!("cannot prepare initial application"))?;
            ensure!(allowed());
            self.start(w, pending, Instant::now() + Duration::from_secs(3))
                .map_err(|_| anyhow::anyhow!("cannot start initial application"))?;
            self.local.started = true;
        }
        let until = Instant::now() + Duration::from_secs(5);
        let pin = loop {
            if let Ok(pin) = self.initial_target(w, id) {
                break pin;
            }
            w.recheck()?;
            ensure!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(50));
        };
        let app = self.approved.get(&id).context("withdrawn")?;
        let capture = ExactWindow::open(
            pin.handle(),
            pin.pid(),
            pin.size(),
            false,
            &app.config,
            || pin.recheck(),
        )?;
        picture(capture, &app.negotiated, &app.config)?;
        pin.recheck_worker(w)
    }
    pub(in crate::workstation) fn processes(&mut self, w: &WorkerIdentity) -> Result<Vec<Process>> {
        self.prune_exited();
        let mut result = vec![];
        let mut prior = std::mem::take(&mut self.extra);
        for (&app, approval) in &self.approved {
            if !approval.withdrawn.get()
                && let Some(running) = self.running.target(app)
            {
                let process = &running.process;
                w.recheck_process(process)?;
                approval.executable.verify_instance(process)?;
                let mut windows = if self.local.terminal == Some(app) {
                    w.terminal_window(process, self.local.shell.as_ref().context("missing shell")?)
                        .into_iter()
                        .collect::<Vec<_>>()
                } else {
                    w.application_windows(process)?
                };
                let index = windows
                    .iter()
                    .position(|p| self.local.main.get(&app) == Some(&p.handle()))
                    .unwrap_or(0);
                let mut additional = vec![];
                let size = if windows.is_empty() {
                    self.local.main.remove(&app);
                    None
                } else {
                    let main = windows.remove(index);
                    self.local.main.insert(app, main.handle());
                    for pin in windows {
                        let found = prior.iter().find_map(|(&id, slot)| {
                            (slot.app == app
                                && slot.window.handle() == pin.handle()
                                && slot.window.recheck_worker(w).is_ok())
                            .then_some(id)
                        });
                        let (id, slot) = if let Some(id) = found {
                            (id, prior.remove(&id).context("capture retired")?)
                        } else {
                            let id = loop {
                                let candidate = rand::random::<u64>() & ((1 << 52) - 1);
                                if candidate != 0
                                    && !self.approved.contains_key(&candidate)
                                    && !prior.contains_key(&candidate)
                                    && !self.extra.contains_key(&candidate)
                                {
                                    break candidate;
                                }
                            };
                            (
                                id,
                                super::super::SurfaceSlot {
                                    app,
                                    window: pin,
                                    registry: Default::default(),
                                },
                            )
                        };
                        additional.push(id);
                        self.extra.insert(id, slot);
                    }
                    Some(main.size())
                };
                result.push(Process {
                    app,
                    pid: process.pid(),
                    created: process.creation_stamp(),
                    size,
                    additional,
                });
            }
        }
        Ok(result)
    }
    pub(in crate::workstation) fn work_command(
        &mut self,
        w: &WorkerIdentity,
        op: Operation,
        allowed: &dyn Fn() -> bool,
    ) -> Result<Answer> {
        match op {
            Operation::Desktop { app, generation } => {
                ensure!(
                    app != 0
                        && generation != 0
                        && !self.approved.contains_key(&app)
                        && self.game.is_none()
                );
                let (n, c) = self
                    .local
                    .video
                    .as_ref()
                    .context("desktop video not configured")?;
                let target = CapturePin::monitor(app, w)?;
                ensure!(allowed());
                picture(target.capture(n, c, || target.check())?, n, c)?;
                if self.desktop.target(app).is_none() {
                    self.desktop
                        .register(
                            generation,
                            Application {
                                id: app,
                                reopen: None,
                            },
                            std::process::id(),
                            (),
                        )
                        .map_err(|_| anyhow::anyhow!("could not bind desktop"))?;
                }
                return Ok(Answer::Done);
            }
            Operation::Terminal { app, generation } => {
                self.prune_exited();
                ensure!(
                    app != 0
                        && generation != 0
                        && self.game.is_none()
                        && self.running.target(app).is_none()
                        && (self.local.terminal == Some(app) || !self.approved.contains_key(&app))
                );
                let (negotiated, config) =
                    self.local.video.clone().context("missing terminal video")?;
                let (executable, instance) = w.prepare_terminal()?;
                let approval = Rc::new(LocalApp {
                    executable,
                    negotiated,
                    config,
                    withdrawn: Default::default(),
                });
                ensure!(allowed());
                self.local.terminal = Some(app);
                self.local.shell = None;
                self.approved.insert(app, approval.clone());
                self.start(
                    w,
                    Reservation {
                        approval,
                        instance,
                        application: Application {
                            id: app,
                            reopen: None,
                        },
                        generation,
                    },
                    Instant::now() + Duration::from_secs(3),
                )
                .map_err(|_| anyhow::anyhow!("terminal launch refused"))?;
            }
            Operation::Restart { generation } => {
                // Close only windows owned by our original approved processes.
                // A veto or an unsaved-document prompt precludes relaunch.
                let mut apps = self.processes(w)?;
                apps.retain(|p| Some(p.app) != self.local.terminal);
                ensure!(!apps.is_empty());
                let until = Instant::now() + Duration::from_secs(5);
                let mut pins = Vec::new();
                for app in &apps {
                    let window = self.initial_target(w, app.app)?;
                    let process = self
                        .running
                        .target(app.app)
                        .context("application lost")?
                        .process
                        .clone();
                    ensure!(process.pid() == app.pid && process.creation_stamp() == app.created);
                    pins.push((window, process));
                }
                for (window, _) in &pins {
                    ensure!(allowed());
                    window.request_close()?;
                }
                for (_, process) in &pins {
                    while !process.exited()? {
                        ensure!(Instant::now() < until);
                        std::thread::sleep(Duration::from_millis(25));
                    }
                }
                self.prune_exited();
                for app in apps {
                    let prepared = self
                        .prepare(
                            w,
                            generation,
                            Application {
                                id: app.app,
                                reopen: None,
                            },
                        )
                        .map_err(|_| anyhow::anyhow!("restart refused"))?;
                    ensure!(allowed());
                    self.start(w, prepared, Instant::now() + Duration::from_secs(2))
                        .map_err(|_| anyhow::anyhow!("restart failed"))?;
                }
            }
            Operation::Close {
                app,
                pid,
                created,
                wait,
            } => {
                let pin = self.initial_target(w, app)?;
                let running = self.running.target(app).context("application exited")?;
                ensure!(
                    pid == running.process.pid()
                        && created == running.process.creation_stamp()
                        && allowed()
                );
                pin.request_close()?;
                if wait {
                    let until = Instant::now() + Duration::from_secs(3);
                    while !running.process.exited()? {
                        ensure!(Instant::now() < until);
                        std::thread::sleep(Duration::from_millis(25));
                    }
                }
            }
            Operation::Playback(route) => {
                ensure!(route != 0 && allowed());
                self.prune_exited();
                let (active, mut mix) = self.local.audio.take().unwrap_or_default();
                ensure!(active == 0 || active == route);
                // Open a process-tree loopback for each approved, pinned
                // application. Never fall back to endpoint-wide loopback.
                mix.retain(|app, (pin, _)| {
                    self.approved.get(app).is_some_and(|a| !a.withdrawn.get())
                        && self
                            .running
                            .target(*app)
                            .is_some_and(|t| t.process.pid() == pin.pid())
                        && pin.recheck_worker(w).is_ok()
                });
                for (&app, approval) in &self.approved {
                    if Some(app) == self.local.terminal
                        || approval.withdrawn.get()
                        || self.running.target(app).is_none()
                        || mix.contains_key(&app)
                    {
                        continue;
                    }
                    // Launching or headless processes have no verified window
                    // yet. Recheck on the next playback tick.
                    let Ok(pin) = self.initial_target(w, app) else {
                        continue;
                    };
                    let capture = ProcessActivation::new(pin.audio_process()?)?;
                    mix.insert(app, (pin, Capture::Opening(capture)));
                }
                let mut mixed = [0f32; 480];
                let mut samples = vec![];
                let mut any = false;
                for (pin, source) in mix.values_mut() {
                    if let Capture::Opening(open) = source {
                        let Some(capture) = open.poll(2)? else {
                            continue;
                        };
                        ensure!(capture.process_identity() == Some(open.identity()));
                        *source = Capture::Live(Box::new(capture));
                    }
                    let Capture::Live(capture) = source else {
                        bail!("playback unavailable")
                    };
                    samples.clear();
                    let ready = capture.read_into(240, &mut samples)?;
                    ensure!(capture.take_trimmed() == 0 && capture.take_discarded() == 0);
                    pin.recheck_worker(w)?;
                    if ready {
                        ensure!(samples.len() == 480 && samples.iter().all(|n| n.is_finite()));
                        for (out, sample) in mixed.iter_mut().zip(&samples) {
                            *out += sample;
                        }
                        any = true;
                    }
                }
                self.local.audio = Some((route, mix));
                return Ok(Answer::Audio(if any {
                    mixed
                        .into_iter()
                        .map(|n| (n.clamp(-1., 1.) * 32767.) as i16)
                        .collect()
                } else {
                    vec![]
                }));
            }
            Operation::StopPlayback(route) => {
                if self
                    .local
                    .audio
                    .as_ref()
                    .is_some_and(|(active, _)| *active == route)
                {
                    self.local.audio = None;
                }
            }
            Operation::Browser {
                visit,
                app,
                event,
                wheel,
            } => {
                ensure!(visit != 0);
                let pin = self
                    .local
                    .selected
                    .get(&app)
                    .and_then(Weak::upgrade)
                    .context("capture retired")?;
                pin.check_worker(w)?;
                let event = Event::decode(&event).map_err(|_| anyhow::anyhow!("invalid input"))?;
                if self.local.input.is_none() {
                    self.local.input = Some((visit, Rc::downgrade(&pin), pin.private_input()?));
                }
                let (active, capture, input) =
                    self.local.input.as_mut().context("input retired")?;
                ensure!(*active == visit && capture.ptr_eq(&Rc::downgrade(&pin)) && allowed());
                if let Some((delta, horizontal)) = wheel {
                    let Event::Move { x, y } = event else {
                        bail!("invalid wheel")
                    };
                    input.wheel(x, y, delta, horizontal)?;
                } else if matches!(event, Event::Release) {
                    self.stop_routes(false)?;
                } else {
                    input.send(event)?;
                }
                pin.check()?;
            }
            Operation::ReleaseBrowser(visit) => {
                if self
                    .local
                    .input
                    .as_ref()
                    .is_some_and(|(v, _, _)| *v == visit)
                {
                    self.stop_routes(false)?;
                }
            }
            _ => bail!("unsupported child command"),
        }
        Ok(Answer::Done)
    }
    pub(in crate::workstation) fn check_held(&mut self) -> Result<()> {
        if self.local.input.is_none()
            || self
                .local
                .checked
                .is_some_and(|t| t.elapsed() < Duration::from_millis(40))
        {
            return Ok(());
        }
        self.local.checked = Some(Instant::now());
        if let Some((_, pin, input)) = &self.local.input
            && (pin.strong_count() == 0 || !input.current())
        {
            self.stop_routes(false)?;
        }
        Ok(())
    }
    pub(in crate::workstation) fn stop_routes(&mut self, media: bool) -> Result<()> {
        if media {
            self.local.audio = None;
            self.local.selected.clear();
        }
        if let Some((_, _, mut input)) = self.local.input.take() {
            input.release()?;
        }
        Ok(())
    }
}
