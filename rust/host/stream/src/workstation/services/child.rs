//! Operations that need the owning capture thread, window registry and
//! encoder. Only the authenticated child service loop can invoke them.
use super::super::{WindowOffers, completion};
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
        identity::{BoundWindow, WindowInput, WorkerIdentity},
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
    pub selected: Option<Weak<BoundWindow>>,
    input: Option<(u64, Weak<BoundWindow>, WindowInput)>,
    audio: Option<(u64, BoundWindow, Capture)>,
    started: bool,
    checked: Option<Instant>,
}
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
        w.application_window(&running.process)
    }
    pub(in crate::workstation) fn prove(
        &self,
        w: &WorkerIdentity,
        hwnd: usize,
        size: (u32, u32),
    ) -> Result<()> {
        let app = self
            .approved
            .get(&self.local.first.context("no initial app")?)
            .context("no approval")?;
        let capture =
            ExactWindow::open(hwnd, std::process::id(), size, false, &app.config, || {
                w.recheck()
            })?;
        picture(capture, &app.negotiated, &app.config)
    }
    pub(in crate::workstation) fn first_picture(
        &mut self,
        w: &WorkerIdentity,
        generation: u64,
        allowed: &dyn Fn() -> bool,
    ) -> Result<()> {
        let id = self.local.first.context("missing initial app")?;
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
        pin.recheck_application(w)
    }
    pub(in crate::workstation) fn processes(&mut self, w: &WorkerIdentity) -> Result<Vec<Process>> {
        self.prune_exited();
        let mut result = vec![];
        for (&app, approval) in &self.approved {
            if !approval.withdrawn.get()
                && let Some(running) = self.running.target(app)
            {
                let process = &running.process;
                w.recheck_process(process)?;
                approval.executable.verify_instance(process)?;
                result.push(Process {
                    app,
                    pid: process.pid(),
                    created: process.creation_stamp(),
                    size: w.application_window(process).ok().map(|pin| pin.size()),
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
        let id = self.local.first.context("no initial approval")?;
        match op {
            Operation::Restart { generation } => {
                // Close only windows owned by our original approved processes.
                // A veto or an unsaved-document prompt precludes relaunch.
                let apps = self.processes(w)?;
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
                    pid == pin.pid() && created == running.process.creation_stamp() && allowed()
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
                if self.local.audio.is_none() {
                    let pin = self.initial_target(w, id)?;
                    let capture = ProcessActivation::new(pin.audio_process()?)?;
                    self.local.audio = Some((route, pin, Capture::Opening(capture)));
                }
                let (active, pin, source) =
                    self.local.audio.as_mut().context("missing playback")?;
                ensure!(*active == route);
                pin.recheck()?;
                if let Capture::Opening(open) = source {
                    let Some(capture) = open.poll(2)? else {
                        return Ok(Answer::Audio(vec![]));
                    };
                    ensure!(capture.process_identity() == Some(open.identity()));
                    *source = Capture::Live(Box::new(capture));
                }
                let Capture::Live(capture) = source else {
                    bail!("playback unavailable")
                };
                ensure!(allowed());
                let mut samples = vec![];
                let ready = capture.read_into(240, &mut samples)?;
                ensure!(capture.take_trimmed() == 0 && capture.take_discarded() == 0);
                pin.recheck()?;
                if !ready {
                    return Ok(Answer::Audio(vec![]));
                }
                ensure!(samples.len() == 480 && samples.iter().all(|n| n.is_finite()));
                return Ok(Answer::Audio(
                    samples
                        .into_iter()
                        .map(|n| (n.clamp(-1., 1.) * 32767.) as i16)
                        .collect(),
                ));
            }
            Operation::StopPlayback(route) => {
                if self
                    .local
                    .audio
                    .as_ref()
                    .is_some_and(|(active, _, _)| *active == route)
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
                ensure!(visit != 0 && app == id);
                let pin = self
                    .local
                    .selected
                    .as_ref()
                    .and_then(Weak::upgrade)
                    .context("capture retired")?;
                pin.recheck_application(w)?;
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
                pin.recheck()?;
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
            self.local.selected = None;
        }
        if let Some((_, _, mut input)) = self.local.input.take() {
            input.release()?;
        }
        Ok(())
    }
}
