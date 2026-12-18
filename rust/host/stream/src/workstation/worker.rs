//! Limited child binding. The SYSTEM host checks the supervisor's process
//! pin independently of every sample supplied by the isolated worker.
use super::recovery::{Mutation, Recovery, RecoveryJournalV2};
use butterpollo_session::workstation::{
    Attachment, Effects, IsolationEvidence, PresentationId, SessionEvidence, VerifiedIsolation,
    catalog::Approved,
    child::{ChildSessions, ChildWorker},
    provider::{ProviderError, ProviderFrame, ProviderSession, ProviderStart, audio, clipboard},
    supervisor::Application,
    transfer::{service, storage::PinnedSource},
};
use rubylight_native_api::workstation as wire;
use std::sync::{Arc, Mutex};

pub type Result<T> = std::result::Result<T, ProviderError>;

#[derive(Default, Clone)]
pub struct Inventory {
    pub displays: Vec<wire::WorkDisplay>,
    pub apps: Vec<wire::WorkApp>,
    pub processes: Vec<wire::ProcessSummary>,
    pub peripherals: Vec<wire::PeripheralSummary>,
    pub terminal: Option<wire::TerminalSummary>,
    pub telemetry: Option<wire::Telemetry>,
}

pub enum Action {
    Start,
    Displays(wire::DisplaysOperation),
    Apps(wire::AppsOperation),
    Manage(wire::ManageOperation),
    RestartApps,
}

pub enum FileRequest {
    Begin(Box<(service::Offer, service::Target)>),
    Direct(
        Box<(
            service::DirectFile,
            butterpollo_session::workstation::transfer::DestinationId,
            rubylight_wire::work_files::Direction,
            service::Target,
        )>,
    ),
    Resume(service::Link),
}

/// Prepared outside the coordinator lock. Only the original attachment may
/// run this completion, after the coordinator rechecks isolation and policy.
pub type FileCompletion<'a> = Box<dyn FnOnce() -> Result<()> + 'a>;

/// Validated, pre-staged presentation switch ready for infallible commit once
/// the session coordinator approves and enforces viewer sharing rules.
#[derive(Clone, Debug)]
pub struct PreparedPresentation {
    pub scope: String,
    pub selected_id: u64,
    pub browser_app: u64,
    pub surface_size: Option<(u32, u32)>,
}

/// Only a trusted, locally provisioned implementation may be installed.
/// Keep OS handles in the limited child. Commands recheck the session and
/// pin the exact object (including PID + creation time) through execution.
/// Never open a default console endpoint when a capability is unavailable.
#[cfg(any(test, feature = "test-support"))]
pub fn video_record(generation: u64, track: (u64, u64), packet: &[u8]) -> Option<Vec<u8>> {
    rubylight_wire::work_bind::video_record(generation, track, packet).ok()
}

pub trait Services: Recovery + Send + Sync {
    /// Fence every remote sender immediately, including browser peers and
    /// game routes. This must not wait on the coordinator or close local apps.
    fn interrupt(&self);
    fn capabilities(&self) -> wire::WorkstationCapabilities {
        Default::default()
    }
    fn provisioned(
        &self,
    ) -> Option<(
        u64,
        butterpollo_session::workstation::setup::WorkstationProvisioning,
    )> {
        None
    }
    fn change_policy(
        &self,
        _: u64,
        _: butterpollo_session::workstation::setup::WorkstationProvisioning,
    ) -> Result<()> {
        Err(ProviderError::Unavailable)
    }
    fn playback_available(&self) -> bool {
        false
    }
    fn track_socket(&self, _: std::sync::Weak<std::net::TcpStream>) -> bool {
        true
    }
    fn authorize_start(&self, _grant: Option<Arc<dyn Fn() -> bool + Send + Sync>>) {}

    fn controller_admitted(&self, _session: &ProviderSession, _member: &Attachment) {}
    fn security_keys(
        &self,
        _session: &ProviderSession,
    ) -> Option<Arc<butterpollo_win_io::workstation::webauthn::Bridge>> {
        None
    }
    fn approved(&self) -> Option<Approved>;
    /// Internal capture identifiers do not confer launch or catalog approval.
    fn can_stream(&self, _member: &Attachment, id: u64) -> bool {
        self.approved().is_some_and(|a| a.contains_key(&id))
    }
    fn presentation(&self) -> String {
        "apps".into()
    }
    /// Validate and stage a presentation change without exposing new media or
    /// mutating visible selection state. Must be followed by
    /// [`Self::commit_presentation`] only after coordinator authorization.
    fn prepare_presentation(
        &self,
        _member: &Attachment,
        scope: &str,
    ) -> Result<PreparedPresentation> {
        if scope == "apps" {
            Ok(PreparedPresentation {
                scope: scope.into(),
                selected_id: 0,
                browser_app: 0,
                surface_size: None,
            })
        } else {
            Err(ProviderError::Unavailable)
        }
    }
    /// Infallibly publish a presentation staged by [`Self::prepare_presentation`].
    fn commit_presentation(&self, _prepared: PreparedPresentation) {}
    fn observe(&self, session: &ProviderSession) -> Result<IsolationEvidence>;
    fn first_frame(
        &self,
        session: &ProviderSession,
        presentation: PresentationId,
    ) -> Result<ProviderFrame>;
    fn effects(&self, generation: u64, effects: Effects) -> Result<()>;
    fn shutdown(&self, generation: u64) -> Result<()>;
    fn inventory(&self, session: &ProviderSession) -> Result<Inventory>;
    /// Include every reversible system change, including a partial start.
    fn plan(&self, generation: u64, action: &Action) -> Result<Vec<Mutation>>;
    fn execute(
        &self,
        session: &ProviderSession,
        action: &Action,
        authorized: &dyn Fn() -> bool,
    ) -> Result<()>;
    /// Local presentation policy chooses the approved windows, never the socket.
    fn windows(&self, _publisher: &Attachment, _member: &Attachment) -> Result<Vec<Application>> {
        Ok(vec![])
    }
    #[cfg(any(test, feature = "test-support"))]
    fn test_window(
        &self,
        _app_id: u64,
    ) -> Option<
        Box<
            dyn butterpollo_session::workstation::presentation::feed::WindowSource<
                    Image = (),
                    Encoded = butterpollo_session::workstation::presentation::bridge::AccessUnit,
                > + Send,
        >,
    > {
        None
    }
    fn emit(
        &self,
        _member: &Attachment,
        _track: (u64, u64),
        _packets: &[Vec<u8>],
        _send: &mut dyn FnMut(&[u8]) -> bool,
    ) -> bool {
        false
    }
    fn audio(&self, _route: &audio::Route) -> Result<Option<Box<dyn audio::AudioPort>>> {
        Ok(None)
    }
    fn revision(&self, _s: &ProviderSession) -> Result<clipboard::Revision> {
        Err(ProviderError::Unavailable)
    }
    /// Take one pending child copy event. The coordinator separately
    /// verifies the live route, direction and format before reading bytes.
    fn clipboard_change(
        &self,
        _member: &Attachment,
        _link: clipboard::Link,
    ) -> Option<(clipboard::Revision, clipboard::Format)> {
        None
    }
    fn copy(
        &self,
        _s: &ProviderSession,
        _revision: clipboard::Revision,
        _format: clipboard::Format,
        _allowed: &dyn Fn() -> bool,
    ) -> Result<std::result::Result<clipboard::Item, clipboard::Error>> {
        Ok(Err(clipboard::Error::Denied))
    }
    fn paste(
        &self,
        _s: &ProviderSession,
        _revision: clipboard::Revision,
        _item: clipboard::Item,
        _allowed: &dyn Fn() -> bool,
    ) -> Result<std::result::Result<clipboard::Revision, clipboard::Error>> {
        Ok(Err(clipboard::Error::Denied))
    }
    fn expire_files(&self) {}
    fn stage_stat(
        &self,
        _member: &Attachment,
        _share: u64,
        _entry: u64,
    ) -> Result<Option<PinnedSource>> {
        Ok(None)
    }
    fn stage_clipboard<'a>(
        &'a self,
        _member: &'a Attachment,
        _revision: clipboard::Revision,
    ) -> Result<FileCompletion<'a>> {
        Ok(Box::new(|| Ok(())))
    }
    fn browse(
        &self,
        _member: &Attachment,
        _request: &wire::FilesRequest,
        _pin: Option<PinnedSource>,
        _revision: u64,
        _allowed: &dyn Fn() -> bool,
    ) -> Result<wire::FilesReply> {
        Err(ProviderError::Unavailable)
    }
    fn file(
        &self,
        _member: &Attachment,
        _offer: Option<service::Offer>,
        _kind: u8,
        _download: bool,
    ) -> Option<FileRequest> {
        None
    }
    fn file_bound(&self, _member: &Attachment, _link: service::Link) {}
    fn downloaded(&self, _member: &Attachment, _link: service::Link) -> Result<()> {
        Ok(())
    }
    fn stage_upload<'a>(
        &'a self,
        member: &'a Attachment,
        _link: service::Link,
        file: std::fs::File,
    ) -> Result<FileCompletion<'a>> {
        Ok(Box::new(move || self.committed(member, file)))
    }
    fn committed(&self, _member: &Attachment, _file: std::fs::File) -> Result<()> {
        Err(ProviderError::Unavailable)
    }
    /// Browser control needs a separate local decision and exclusive routing.
    fn approve_browser(&self, m: &Attachment, visit: u64) -> bool {
        self.browser_control(m, visit)
    }
    fn browser_video(
        &self,
        _member: &Attachment,
        _app: u64,
        _picture: &butterpollo_session::workstation::presentation::bridge::AccessUnit,
    ) -> bool {
        false
    }
    fn browser_alive(&self, _visit: u64) -> bool {
        true
    }
    fn browser_pending(&self, _member: &Attachment) -> bool {
        false
    }
    fn browser_control(&self, _member: &Attachment, _visit: u64) -> bool {
        false
    }
    fn signal(
        self: Arc<Self>,
        _member: &Attachment,
        _visit: u64,
        _control: bool,
        _deadline: std::time::Instant,
        _message: &serde_json::Value,
    ) -> Result<Option<serde_json::Value>> {
        Err(ProviderError::Unavailable)
    }
    fn close_browser(&self, _visit: u64) {}
    fn games(&self) -> Option<&dyn super::games::PrivateGames> {
        None
    }
}

pub(super) struct Resources {
    pub services: Arc<dyn Services>,
    pub journal: Mutex<RecoveryJournalV2>,
}

impl Resources {
    pub fn apply<T>(
        &self,
        generation: u64,
        action: &Action,
        run: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let mut journal = self
            .journal
            .lock()
            .map_err(|_| ProviderError::Unavailable)?;
        let checkpoint = journal.checkpoint();
        let changes = self.services.plan(generation, action)?;
        journal
            .prepare(generation, changes)
            .map_err(|_| ProviderError::Unavailable)?;
        let result = run();
        if result.is_err() {
            journal
                .unwind(checkpoint, self.services.as_ref())
                .map_err(|_| ProviderError::Unavailable)?;
        }
        result
    }
    pub fn recover(&self) -> Result<()> {
        self.journal
            .lock()
            .map_err(|_| ProviderError::Unavailable)?
            .unwind(0, self.services.as_ref())
            .map_err(|_| ProviderError::Unavailable)
    }
}

pub(super) struct Worker {
    resources: Arc<Resources>,
    verified: VerifiedIsolation,
    bound: Option<ProviderSession>,
}
impl Worker {
    pub fn new(resources: Arc<Resources>, verified: VerifiedIsolation) -> Self {
        Self {
            resources,
            verified,
            bound: None,
        }
    }
    fn check(&self, s: &ProviderSession) -> Result<&dyn Services> {
        if self.bound.as_ref() != Some(s) {
            return Err(ProviderError::Unavailable);
        }
        Ok(self.resources.services.as_ref())
    }
}
impl ChildWorker for Worker {
    fn bind(
        &mut self,
        start: &ProviderStart,
        sessions: ChildSessions,
        pinned: Option<&SessionEvidence>,
    ) -> Result<SessionEvidence> {
        let pin = pinned.ok_or(ProviderError::Unavailable)?;
        if self.bound.is_some()
            || pin.console_session_id != sessions.parent
            || pin.target.session_id != sessions.child
            || pin.target.account != self.verified.identity().account
            || pin.target.provider != self.verified.identity().provider
        {
            return Err(ProviderError::Unavailable);
        }
        let session = ProviderSession {
            generation: start.generation,
            identity: pin.target.clone(),
        };
        let live = self.resources.services.observe(&session)?;
        if &live.session != pin {
            return Err(ProviderError::Unavailable);
        }
        self.verified = if self.verified.identity() == &session.identity {
            self.verified.revalidate(&live)
        } else {
            // A new helper has new leases. It must prove all boundaries anew.
            live.verify()
        }
        .map_err(|_| ProviderError::Unavailable)?;
        self.bound = Some(session);
        Ok(pin.clone())
    }
    fn observe(&mut self, s: &ProviderSession) -> Result<IsolationEvidence> {
        let live = self.check(s)?.observe(s)?;
        self.verified = self
            .verified
            .revalidate(&live)
            .map_err(|_| ProviderError::Unavailable)?;
        Ok(live)
    }
    fn first_frame(
        &mut self,
        s: &ProviderSession,
        presentation: PresentationId,
    ) -> Result<ProviderFrame> {
        self.check(s)?.first_frame(s, presentation)
    }
    fn apply_effects(&mut self, generation: u64, effects: Effects) -> Result<()> {
        if self
            .bound
            .as_ref()
            .is_some_and(|s| s.generation != generation)
        {
            return Err(ProviderError::Unavailable);
        }
        self.resources.services.effects(generation, effects)?;
        self.resources
            .journal
            .lock()
            .map_err(|_| ProviderError::Unavailable)?
            .release(generation, effects, self.resources.services.as_ref())
            .map_err(|_| ProviderError::Unavailable)
    }
    fn shutdown(&mut self, generation: u64) -> Result<()> {
        if self
            .bound
            .as_ref()
            .is_some_and(|s| s.generation != generation)
        {
            return Err(ProviderError::Unavailable);
        }
        self.resources.services.shutdown(generation)?;
        self.bound = None;
        Ok(())
    }
    fn desktop_ended(&mut self, _generation: u64) -> Result<()> {
        self.resources.recover()
    }
}
impl audio::AudioWorker for Worker {
    fn open_audio(&mut self, route: &audio::Route) -> Result<Option<Box<dyn audio::AudioPort>>> {
        self.check(route.session())?.audio(route)
    }
}
impl clipboard::ClipboardWorker for Worker {
    fn revision(&mut self, s: &ProviderSession) -> Result<clipboard::Revision> {
        self.check(s)?.revision(s)
    }
    fn copy(
        &mut self,
        s: &ProviderSession,
        revision: clipboard::Revision,
        format: clipboard::Format,
        allowed: &dyn Fn() -> bool,
    ) -> Result<std::result::Result<clipboard::Item, clipboard::Error>> {
        self.check(s)?.copy(s, revision, format, allowed)
    }
    fn paste(
        &mut self,
        s: &ProviderSession,
        revision: clipboard::Revision,
        item: clipboard::Item,
        allowed: &dyn Fn() -> bool,
    ) -> Result<std::result::Result<clipboard::Revision, clipboard::Error>> {
        self.check(s)?.paste(s, revision, item, allowed)
    }
}
