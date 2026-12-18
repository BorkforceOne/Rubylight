//! Limited helper entry points. Both stay inert until the private SYSTEM
//! pipe and the first role-specific request have been authenticated.

mod services;
use super::service::{Answer, Operation, Process, Setup};
use super::{POLL, Pipe, ProviderResult, WorkstationMedia, private, process};
use crate::audio_route::workstation::ChildPlaybackPin;
use crate::workstation::{
    clipboard::ClipboardPrivacyWatch,
    desktop::{SignIn, child_desktop},
    identity::{ApprovedExecutable, WorkerIdentity, WorkerPeer},
};
use anyhow::{Context, Result, ensure};
use butterpollo_session::workstation::{
    child::ChildSessions,
    presentation::{
        bridge::{ApprovalScope, Binding, Selection, WatchedPort, Worker},
        feed::WindowSource,
    },
    provider::ProviderError,
    retained::RetainedDesktop,
    supervisor::{
        Application, Endpoint, HelperArgs, HelperPlatform, LaunchBackend, LaunchQueue, LaunchReply,
        LaunchRequest, Provision, Request, WorkerHandler,
    },
};
use std::{
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};

/// The stream layer supplies only previously approved application windows.
/// No window discovery, HWND or application path on the pipe.
pub trait WindowFactory: LaunchBackend<WorkerIdentity> {
    type Source: WindowSource<Encoded = Vec<u8>>;
    fn configure_video(
        &mut self,
        video: butterpollo_media_policy::workstation::app_video::AppVideo,
    ) -> Result<()>;
    fn approve(
        &mut self,
        id: u64,
        image: ApprovedExecutable,
        video: butterpollo_media_policy::workstation::app_video::AppVideo,
    ) -> Result<()>;
    fn withdraw(&mut self, id: u64);
    fn select(
        &mut self,
        worker: &WorkerIdentity,
        generation: u64,
        scope: ApprovalScope,
        application: Application,
    ) -> ProviderResult<Selection>;
    fn claim(
        &mut self,
        worker: &WorkerIdentity,
        selection: Selection,
    ) -> ProviderResult<Self::Source>;
    fn clear(&mut self);
    fn prove_capture(&self, worker: &WorkerIdentity, hwnd: usize, size: (u32, u32)) -> Result<()>;
    fn first(
        &mut self,
        worker: &WorkerIdentity,
        generation: u64,
        allowed: &dyn Fn() -> bool,
    ) -> Result<()>;
    fn inventory(&mut self, worker: &WorkerIdentity) -> Result<Vec<Process>>;
    fn dispatch(
        &mut self,
        worker: &WorkerIdentity,
        op: Operation,
        allowed: &dyn Fn() -> bool,
    ) -> Result<Answer>;
    fn release(&mut self, media: bool) -> Result<()>;
    fn check_input(&mut self) -> Result<()>;
}

/// Return None only for normal host invocations. Never fall through to
/// launching the gaming host on a malformed invocation or a broken pipe.
pub fn run_helper(factory: impl WindowFactory) -> Option<Result<()>> {
    match HelperArgs::parse(std::env::args_os().skip(1)) {
        Ok(None) => None,
        Ok(Some(args)) => Some(
            serve(args, factory).map_err(|_| anyhow::anyhow!("workstation helper unavailable")),
        ),
        Err(_) => Some(Err(anyhow::anyhow!(
            "invalid workstation helper invocation"
        ))),
    }
}

/// This helper explicitly requests no RDP audio and no clipboard redirection.
/// Neither a discovered route nor an unknown setting can be accepted as
/// evidence that the worker remains in that configuration.
struct PrivateWorker {
    identity: WorkerIdentity,
    clipboard: ClipboardPrivacyWatch,
    audio: ChildPlaybackPin,
    playback: bool,
}

impl PrivateWorker {
    fn unchanged(&self) -> bool {
        self.clipboard.unchanged() && self.audio.unchanged()
    }

    fn recheck(&self) -> Result<()> {
        ensure!(self.unchanged(), "worker route changed");
        // Both watches bracket their observations with live identity checks.
        self.audio.recheck()?;
        self.clipboard.recheck()?;
        ensure!(self.unchanged(), "worker route changed");
        Ok(())
    }
}

type PrivateFeed<S> = Worker<WatchedPort<WorkstationMedia>, S>;

struct WindowsVideo<F: WindowFactory> {
    host: u32,
    factory: F,
    pending: LaunchQueue<F::Prepared>,
    feeds: VecDeque<PrivateFeed<F::Source>>,
}

impl<F: WindowFactory> WorkerHandler<Rc<PrivateWorker>> for WindowsVideo<F> {
    fn provision(&mut self, worker: &Rc<PrivateWorker>, approval: Provision) -> ProviderResult<()> {
        let (id, handle, fingerprint, video) = approval.into_parts();
        private(worker.recheck())?;
        // SAFETY: this private handler runs only on the owner- and PID-checked
        // SYSTEM pipe. Installed created a fresh duplicate into this exact
        // pinned process. Endpoint checks the generation, sequence and unused
        // approval key before handing it to this sole consumer.
        let image = private(unsafe { ApprovedExecutable::accept_from_host(handle, fingerprint) })?;
        private(worker.recheck())?;
        private(self.factory.approve(id, image, video))
    }

    fn withdraw(&mut self, _: &Rc<PrivateWorker>, id: u64) -> ProviderResult<()> {
        self.pending.withdraw(id);
        self.factory.withdraw(id);
        self.feeds.retain_mut(|feed| !feed.withdraw_application(id));
        Ok(())
    }

    fn launch(
        &mut self,
        worker: &Rc<PrivateWorker>,
        generation: u64,
        request: LaunchRequest,
    ) -> ProviderResult<LaunchReply> {
        self.pending
            .dispatch(&mut self.factory, &worker.identity, generation, request)
    }

    fn select(
        &mut self,
        worker: &Rc<PrivateWorker>,
        generation: u64,
        scope: ApprovalScope,
        application: Application,
    ) -> ProviderResult<Selection> {
        self.factory
            .select(&worker.identity, generation, scope, application)
    }

    fn bind(&mut self, worker: &Rc<PrivateWorker>, binding: Binding) -> ProviderResult<()> {
        if self.feeds.len() >= 32 {
            return Err(ProviderError::Unavailable);
        }
        let channel = private(WorkstationMedia::client(&binding.pipe_id(), self.host))?;
        let source = self.factory.claim(&worker.identity, binding.selection())?;
        // A feed cannot extend the lifetime of the worker or its watches.
        let live = Rc::downgrade(worker);
        let channel = WatchedPort::new(channel, move || {
            live.upgrade().is_some_and(|worker| worker.unchanged())
        })?;
        self.feeds.push_back(Worker::new(channel, binding, source)?);
        Ok(())
    }
}

fn serve<F: WindowFactory>(args: HelperArgs, mut factory: F) -> Result<()> {
    ensure!(
        args.host != std::process::id() && !process::is_system() && !process::elevated()?,
        "workstation helper needs a limited user"
    );
    let pipe = Pipe::workstation_client(&args.pipe, args.host)?;
    let until = Instant::now() + Duration::from_secs(12);
    let Setup {
        video,
        playback,
        pipes,
        display,
    } = loop {
        if let Some(setup) = pipe.receive::<Setup>()? {
            break setup;
        }
        ensure!(Instant::now() < until);
        std::thread::sleep(POLL);
    };
    let owner = args.role == butterpollo_session::workstation::supervisor::Role::Owner;
    ensure!(if owner {
        pipes.is_none()
    } else {
        display.is_none()
    });
    if !owner {
        crate::workstation::identity::detach_process_console();
    }
    if !owner && let Some(video) = video {
        ensure!(pipes.is_some());
        factory.configure_video(video)?;
    }
    let display = display
        .map(|(id, keys, image_id)| {
            crate::workstation::webauthn::attach(&keys, args.host, u128::from_le_bytes(image_id))?;
            crate::workstation::desktop::resize::DisplayServer::attach(&id, args.host)
        })
        .transpose()?;
    let mut services = pipes
        .map(|ids| services::Server::new(ids, args.host))
        .transpose()?;
    let speakers =
        if playback && args.role == butterpollo_session::workstation::supervisor::Role::Owner {
            Some(crate::audio_route::workstation::PlaybackCandidate::acquire()?)
        } else {
            None
        };
    let mut endpoint = Endpoint::new(
        args.role,
        Windows {
            host: args.host,
            control_id: args.pipe,
            playback,
            speakers,
            display,
        },
    );
    let mut video = WindowsVideo {
        host: args.host,
        factory,
        pending: LaunchQueue::default(),
        feeds: VecDeque::new(),
    };
    let start = Instant::now();
    let mut active = false;
    let mut checked = start;
    while !endpoint.finished() {
        video.pending.expire();
        ensure!(
            active || start.elapsed() < Duration::from_secs(15),
            "workstation startup expired"
        );
        let mut busy = false;
        if let Some(request) = pipe.receive::<Request>()? {
            let reply = endpoint
                .answer_with_worker(request, Some(&mut video))
                .map_err(|_| anyhow::anyhow!("workstation request refused"))?;
            active = true;
            busy = true;
            if !endpoint.worker_bound() {
                video.pending.clear();
                video.feeds.clear();
                video.factory.clear();
            }
            pipe.send(&reply)?;
        }
        // The retained desktop runs its own STA heartbeat. A worker cannot
        // regain a lost desktop just because the next check looks familiar.
        if active && checked.elapsed() >= Duration::from_secs(1) {
            endpoint.heartbeat();
            checked = Instant::now();
            if !endpoint.worker_bound() {
                video.pending.clear();
                video.feeds.clear();
                video.factory.clear();
            }
        }
        if let (Some(server), Some((worker, generation))) = (&mut services, endpoint.bound_worker())
        {
            busy |= server.pump(worker, generation, &mut video)?;
        }
        // Check the control pipe between media requests, even if every
        // window is busy. Rotate idle feeds without sleeping per window.
        for _ in 0..video.feeds.len() {
            let Some(mut feed) = video.feeds.pop_front() else {
                break;
            };
            if let Ok(served) = feed.pump() {
                video.feeds.push_back(feed);
                if served {
                    busy = true;
                    break;
                }
            }
        }
        if !busy {
            super::wait_for_pipe(if video.feeds.is_empty() && services.is_none() {
                Duration::from_millis(2)
            } else {
                Duration::from_micros(250)
            });
        }
    }
    Ok(())
}

struct Windows {
    display: Option<crate::workstation::desktop::resize::DisplayPipe>,
    host: u32,
    control_id: String,
    playback: bool,
    speakers: Option<crate::audio_route::workstation::PlaybackCandidate>,
}

impl HelperPlatform for Windows {
    type Worker = Rc<PrivateWorker>;
    type Peer = WorkerPeer;

    fn owner(&self, parent: u32, prompt: bool) -> ProviderResult<RetainedDesktop> {
        if private(process::current_session())? != parent || process::console_session() != parent {
            return Err(ProviderError::Unavailable);
        }
        if let Some(display) = &self.display {
            let sign_in = if prompt {
                SignIn::LocalWindowsPrompt
            } else {
                SignIn::Automatic
            };
            return private(crate::workstation::desktop::provisioned(
                sign_in,
                self.speakers.as_ref(),
                display.clone(),
            ));
        }
        if self.speakers.is_some() {
            return Err(ProviderError::Unavailable);
        }
        Ok(child_desktop(if prompt {
            SignIn::LocalWindowsPrompt
        } else {
            SignIn::Automatic
        }))
    }

    fn enter(&self, pair: ChildSessions) -> ProviderResult<Self::Worker> {
        let identity = private(WorkerIdentity::capture_supervised(
            pair,
            &self.control_id,
            self.host,
        ))?;
        let clipboard = private(ClipboardPrivacyWatch::acquire(&identity))?;
        let audio = private(if self.playback {
            ChildPlaybackPin::acquire(&identity)
        } else {
            ChildPlaybackPin::require_audio_off(&identity)
        })?;
        let worker = Rc::new(PrivateWorker {
            identity,
            clipboard,
            audio,
            playback: self.playback,
        });
        private(worker.recheck())?;
        Ok(worker)
    }

    fn pin(
        &self,
        pair: ChildSessions,
        pid: u32,
        created: u64,
    ) -> ProviderResult<(WorkerPeer, u64)> {
        let peer = private(WorkerPeer::bind(pair.parent, pair.child, pid, created))?;
        let evidence = private(peer.session_evidence())?;
        Ok((peer, evidence.target.logon_id))
    }

    fn check_worker(&self, worker: &Self::Worker) -> ProviderResult<()> {
        private(worker.recheck())
    }

    fn check_peer(&self, peer: &WorkerPeer) -> ProviderResult<()> {
        if let Some(pin) = &self.speakers {
            private(pin.recheck())?;
        }
        private(peer.recheck())
    }
}
