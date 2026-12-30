//! The supervisor of a Work desktop, which never starts one here.
pub use super::identity::{PlaybackSource, WorkerIdentity};
use super::{Never, identity::ApprovedExecutable, unsupported};
use crate::ipc::WorkstationMedia;
use anyhow::Result;
use butterpollo_config::config::Config;
use butterpollo_media_policy::{rtsp::Negotiated, workstation::app_video::AppVideo};
use butterpollo_session::workstation::{
    child::ChildSessions,
    presentation::{
        bridge::{ApprovalScope, Selection},
        feed::WindowSource,
    },
    provider::ProviderError,
    supervisor::{
        AccountKey, Application, Channel, LaunchBackend, Launcher, Reply, Request,
        SupervisedDesktop, VideoLauncher, WorkerStamp,
    },
};
use service::{Answer, Operation, Process};

pub mod service;
pub mod setup;
pub mod share;

type ProviderResult<T> = std::result::Result<T, ProviderError>;

/// No Windows executable-sharing delay applies on this platform.
pub fn patience_ends() -> std::time::Instant {
    std::time::Instant::now()
}
pub fn patiently(path: &std::path::Path, _: std::time::Instant) -> Result<ApprovedExecutable> {
    ApprovedExecutable::pin(path)
}

#[derive(Clone)]
pub struct ApprovedApplication(Never);
impl ApprovedApplication {
    pub fn new(
        _id: u64,
        image: &ApprovedExecutable,
        _settings: &Negotiated,
        _config: &Config,
    ) -> Result<Self> {
        match image.0 {}
    }
    pub fn id(&self) -> u64 {
        match self.0 {}
    }
}

pub trait WindowFactory: LaunchBackend<WorkerIdentity> {
    type Source: WindowSource<Encoded = Vec<u8>>;
    fn configure_video(&mut self, video: AppVideo) -> Result<()>;
    fn approve(&mut self, id: u64, image: ApprovedExecutable, video: AppVideo) -> Result<()>;
    fn withdraw(&mut self, id: u64);
    fn enter_game(
        &mut self,
        game: u32,
        devices: std::rc::Rc<super::controllers::WorkerDevices>,
        speakers: Box<dyn Fn() -> Result<()>>,
    ) -> Result<()>;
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
    fn playback_sources(&mut self, _worker: &WorkerIdentity) -> Result<Vec<PlaybackSource>> {
        Ok(Vec::new())
    }
}

/// No program argument starts a helper of Work.
pub fn run_helper(_factory: impl WindowFactory) -> Option<Result<()>> {
    None
}

pub fn provisioned_desktop(
    _sign_in: super::desktop::SignIn,
    _apps: Vec<ApprovedApplication>,
    _link: service::WorkerLink,
    _playback: bool,
    _microphone: bool,
    _needs_one: bool,
) -> Result<
    SupervisedDesktop<impl VideoLauncher<Media = WorkstationMedia, Handle: Send> + Send + use<>>,
> {
    Err::<SupervisedDesktop<Unavailable>, _>(unsupported())
}

pub fn game_launcher(
    _app: u32,
    image: ApprovedExecutable,
    _video: (&Negotiated, &Config),
    _link: service::WorkerLink,
) -> Result<impl VideoLauncher<Media = WorkstationMedia, Handle: Send> + Send + 'static + use<>> {
    Ok(Unavailable(image.0))
}

/// The launcher the types above name. None can exist.
struct Unavailable(Never);
impl Channel for Unavailable {
    fn exchange(&mut self, _request: Request) -> ProviderResult<Reply> {
        match self.0 {}
    }
    fn reap(&mut self) -> ProviderResult<()> {
        match self.0 {}
    }
    fn stop(&mut self) {
        match self.0 {}
    }
}
impl Launcher for Unavailable {
    type Handle = Self;
    fn owner(&mut self) -> ProviderResult<(Self, u32)> {
        match self.0 {}
    }
    fn worker(&mut self, _: &Self, _: ChildSessions) -> ProviderResult<(Self, WorkerStamp)> {
        match self.0 {}
    }
    fn verify(
        &self,
        _: &Self,
        _: &Self,
        _: ChildSessions,
        _: WorkerStamp,
    ) -> ProviderResult<AccountKey> {
        match self.0 {}
    }
    fn verify_closed(&self, _: &Self, _patient: bool) -> ProviderResult<()> {
        match self.0 {}
    }
}
impl VideoLauncher for Unavailable {
    type Media = WorkstationMedia;
    fn prepare_media(&self, _: &Self) -> ProviderResult<(WorkstationMedia, String)> {
        match self.0 {}
    }
    fn verify_media(&self, _: &Self, _: &WorkstationMedia) -> ProviderResult<()> {
        match self.0 {}
    }
}
