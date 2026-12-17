//! One isolated application feed. Keep at most one hardware submission in
//! flight. Hold its original capture ticket until a complete picture arrives.

pub mod input;
mod pacing;
pub mod video;
pub use pacing::{StreamFormat, Tick, TickState};

use super::{
    Attachment, Capture, Coordinator, CoordinatorError, Picture, Receiver, Surface,
    WorkstationProvider, stale,
};
use crate::workstation::{
    ActionKind, Role,
    game::audio,
    provider::{CoordinatorPhase, ProviderError},
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Weak, atomic::Ordering};
use std::time::{Duration, Instant};

const ENCODE_LIMIT: Duration = Duration::from_secs(5);

/// A read-only focus or hit test on an application window. Points are
/// physical pixels relative to the captured client area. No keys, buttons,
/// screen coordinates or target handles are accepted.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum InputTarget {
    Keyboard {},
    Pointer { x: u32, y: u32 },
}

/// A transient observation. It cannot authorize input or establish isolation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetObservation {
    Matched,
    Unconfirmed,
}

/// Worker-local check of one exact control. None checks a held target without
/// another event. A new point must still address the pinned control while a
/// button is held. A pin cannot authorize an event or cross the media pipe.
pub type TargetPin = Box<dyn Fn(Option<InputTarget>) -> bool>;

/// A worker returns either one complete access unit or a pending submission.
/// Only the actual codec output determines whether it is independently decodable.
pub enum Output<T> {
    Pending,
    Whole { data: T, independent: bool },
}

/// The worker must pin a single window for the entire lifetime of the source.
/// Times must be sampled from the original capture on the local monotonic clock.
pub trait WindowSource {
    type Image;
    type Encoded;
    /// Authentication binds the worker to exactly one negotiated format.
    /// A source lacking this evidence cannot serve a worker media pipe.
    fn stream_format(&self) -> Result<StreamFormat, ProviderError> {
        Err(ProviderError::Unavailable)
    }
    /// Available only to approved application feeds. Pin this worker's
    /// entire child display arrangement and reject subsequent changes.
    fn workspace_displays(&mut self) -> Result<video::Topology, ProviderError> {
        Err(ProviderError::Unavailable)
    }
    fn recheck(&mut self) -> Result<(), ProviderError>;
    fn observe_target(&mut self, _target: InputTarget) -> Result<TargetObservation, ProviderError> {
        Ok(TargetObservation::Unconfirmed)
    }
    /// A one-time focus observation cannot establish continuity for a held
    /// key or button. Workers without this guard must refuse input.
    fn pin_target(&mut self, _target: InputTarget) -> Result<Option<TargetPin>, ProviderError> {
        Ok(None)
    }
    fn application_id(&self) -> Option<u64> {
        None
    }
    /// Only a game source with independently verified speaker isolation
    /// and process capture for this exact window may return sound. An
    /// ordinary Work source (including the audio-off child) must refuse.
    fn game_audio(
        &mut self,
        _format: audio::Format,
    ) -> Result<Option<audio::Packet>, ProviderError> {
        Err(ProviderError::Unavailable)
    }
    /// Unsupported until this source can open an isolated, window-bound route.
    fn open_input(&mut self) -> Result<Option<Box<dyn input::Endpoint>>, ProviderError> {
        Ok(None)
    }
    fn acquire(&mut self) -> Result<Option<(Instant, Self::Image)>, ProviderError>;
    fn encode(
        &mut self,
        image: Self::Image,
        request_key: bool,
        bitrate_kbps: u32,
    ) -> Result<Output<Self::Encoded>, ProviderError>;
    fn poll(&mut self) -> Result<Output<Self::Encoded>, ProviderError>;
}

pub struct Feed<S: WindowSource> {
    input: Option<input::Lease>,
    pacing: Option<pacing::Pacing>,
    surface: Surface,
    source: Option<S>,
    // Only the saved-workspace endpoint can supply the approved document.
    // A worker's numeric application ID does not establish that reference.
    saved_application: Option<rubylight_native_api::workspace::Application>,
    approved: Option<Box<dyn Fn() -> bool + Send + Sync>>,
    pending: Option<(Capture, Instant)>,
    ready: Option<Picture<S::Encoded>>,
    last_completed: u64,
    after: Instant,
    request_key: bool,
}

impl<S: WindowSource> Feed<S> {
    pub fn new(surface: Surface, source: S) -> Self {
        Self {
            input: None,
            pacing: None,
            surface,
            source: Some(source),
            saved_application: None,
            approved: None,
            pending: None,
            ready: None,
            last_completed: 0,
            after: Instant::now(),
            request_key: true,
        }
    }

    pub(in crate::workstation) fn require_approval(
        &mut self,
        check: impl Fn() -> bool + Send + Sync + 'static,
    ) {
        // An app approval supplements the original publisher grant. Always
        // check that grant last, including after a blocking approval lookup.
        let previous = self.approved.take();
        self.approved = Some(Box::new(move || {
            check() && previous.as_ref().is_none_or(|current| current())
        }));
    }

    /// Enable authenticated workspace invitations for an instance launched
    /// from a local executable approval, without granting a reopen reference.
    /// The private worker's selected application ID must agree independently.
    pub fn bind_provisioned_window(
        &mut self,
        id: u64,
        current: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<(), ProviderError> {
        self.bind_saved_application(
            rubylight_native_api::workspace::Application { id, reopen: None },
            current,
        )
    }

    pub(in crate::workstation) fn bind_saved_application(
        &mut self,
        app: rubylight_native_api::workspace::Application,
        current: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<(), ProviderError> {
        if self.saved_application.is_some()
            || self.source.as_ref().and_then(WindowSource::application_id) != Some(app.id)
            || !current()
        {
            self.retire();
            return Err(ProviderError::Unavailable);
        }
        self.require_approval(current);
        self.saved_application = Some(app);
        Ok(())
    }

    fn retire_live<P: WorkstationProvider>(&mut self, host: &mut Coordinator<P>) {
        self.retire();
        video::retire_incomplete(host, self.surface.publisher.id);
    }

    fn check_approval<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
    ) -> Result<(), CoordinatorError> {
        if self.saved_application.is_some_and(|app| {
            self.source.as_ref().and_then(WindowSource::application_id) != Some(app.id)
        }) || self.approved.as_ref().is_some_and(|check| !check())
        {
            self.retire_live(host);
            return Err(stale());
        }
        Ok(())
    }

    pub fn subscribe<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        member: &Attachment,
    ) -> Result<Receiver, CoordinatorError> {
        self.check_approval(host)?;
        let receiver = self.surface.subscribe(host, member)?;
        // A picture can already be in the OS frame pool before it gets a
        // sequence. New viewers cannot see those pixels even if it is an IDR.
        self.after = Instant::now();
        self.request_keyframe();
        Ok(receiver)
    }

    pub fn request_keyframe(&mut self) {
        self.request_key = true;
        if let Some(pacing) = &mut self.pacing {
            pacing.refresh();
        }
    }

    pub fn retire(&mut self) {
        self.saved_application = None;
        self.input = None;
        self.pacing = None;
        self.surface.retire();
        self.ready = None;
        self.pending = None;
        self.source = None;
    }

    pub(in crate::workstation) fn game_audio<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        receiver: &Receiver,
        format: audio::Format,
    ) -> Result<Option<audio::Packet>, CoordinatorError> {
        if self.saved_application.is_none()
            || receiver.attachment != self.surface.publisher
            || !Weak::ptr_eq(&receiver.source, &Arc::downgrade(&self.surface.active))
            || !self.surface.active.load(Ordering::Acquire)
            || host.owned_session() != Some(&self.surface.provider)
            || !host.exclusive_game_owner(&receiver.attachment)
        {
            return Err(stale());
        }
        self.check_approval(host)?;
        // Never start sound before the first successful picture or while
        // waiting for recovery from a rejected video batch.
        if receiver.needs_keyframe || receiver.floor == 0 || self.last_completed != receiver.floor {
            return Ok(None);
        }
        host.recheck_isolation()?;
        self.check_approval(host)?;
        let packet = self
            .source
            .as_mut()
            .ok_or_else(stale)?
            .game_audio(format)
            .map_err(CoordinatorError::Provider)?;
        host.recheck_isolation()?;
        self.check_approval(host)?;
        if !self.surface.active.load(Ordering::Acquire)
            || !host.exclusive_game_owner(&receiver.attachment)
        {
            return Err(stale());
        }
        Ok(packet)
    }

    /// Just like a picture, an audio reply can outlive its route while in
    /// transit. Confirm the same worker after preparing the outbound batch.
    pub(in crate::workstation) fn recheck_game_audio<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        receiver: &Receiver,
    ) -> Result<(), CoordinatorError> {
        self.source
            .as_mut()
            .ok_or_else(stale)?
            .recheck()
            .map_err(CoordinatorError::Provider)?;
        self.check_approval(host)?;
        if !self.surface.active.load(Ordering::Acquire)
            || host.owned_session() != Some(&self.surface.provider)
            || !host.exclusive_game_owner(&receiver.attachment)
        {
            return Err(stale());
        }
        Ok(())
    }

    /// Ask the worker that captured the owner's last delivered picture.
    /// A viewer, another feed of the same presentation, a skipped picture
    /// or an old attachment cannot query the foreground or pointer target.
    /// Even a match must never be reused as a grant for a later event.
    pub fn observe_input_target<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        receiver: &Receiver,
        presented: u64,
        target: InputTarget,
    ) -> Result<TargetObservation, CoordinatorError> {
        if receiver.attachment.role != Role::Control
            || receiver.attachment != self.surface.publisher
            || !Weak::ptr_eq(&receiver.source, &Arc::downgrade(&self.surface.active))
            || !self.surface.active.load(Ordering::Acquire)
            || host.owned_session() != Some(&self.surface.provider)
            || host.phase() != CoordinatorPhase::Active
            || receiver.needs_keyframe
            || presented == 0
            || receiver.floor != presented
            || self.last_completed != presented
        {
            return Err(stale());
        }
        self.check_approval(host)?;
        let input = host.queue(&receiver.attachment, ActionKind::Input)?;
        if host.dispatch(input)? != ActionKind::Input {
            return Err(stale());
        }
        self.check_approval(host)?;
        let source = self.source.as_mut().ok_or_else(stale)?;
        let result = source.recheck().and_then(|_| {
            let observation = source.observe_target(target)?;
            source.recheck()?;
            Ok(observation)
        });
        let observation = match result {
            Ok(observation) => observation,
            Err(error) => {
                self.retire_live(host);
                return Err(CoordinatorError::Provider(error));
            }
        };
        host.recheck_isolation()?;
        self.check_approval(host)?;
        host.workstation()
            .ok_or_else(stale)?
            .validate_attachment(&receiver.attachment)
            .map_err(CoordinatorError::Policy)?;
        Ok(observation)
    }

    /// Advance once. Deliver the current picture to each intended member
    /// before the next call. Idle and asynchronous polls never block for input.
    pub fn advance<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        bitrate_kbps: u32,
    ) -> Result<bool, CoordinatorError> {
        if self.pacing.is_some() {
            return self.advance_paced(host, bitrate_kbps);
        }
        self.drive(host, bitrate_kbps)
    }

    fn drive<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        bitrate_kbps: u32,
    ) -> Result<bool, CoordinatorError> {
        self.check_approval(host)?;
        self.ready = None;
        let result = self.step(host, bitrate_kbps);
        if result.is_err() {
            self.retire_live(host);
        }
        result
    }

    fn step<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        bitrate_kbps: u32,
    ) -> Result<bool, CoordinatorError> {
        let source = self.source.as_mut().ok_or_else(stale)?;
        // Secure desktop transitions are terminal for this application feed.
        if host.phase() != CoordinatorPhase::Active {
            return Err(stale());
        }
        host.recheck_isolation()?;
        if !host.workstation().is_some_and(|ws| {
            ws.accepts_publisher(self.surface.publisher.id, self.surface.presentation)
        }) {
            return Err(stale());
        }
        let (ticket, started, output) = if let Some((ticket, started)) = self.pending.take() {
            if started.elapsed() >= ENCODE_LIMIT {
                return Err(unavailable());
            }
            source.recheck().map_err(CoordinatorError::Provider)?;
            (ticket, started, source.poll())
        } else {
            let frame = source.acquire().map_err(CoordinatorError::Provider)?;
            let Some((captured, image)) = frame else {
                return Ok(false);
            };
            let started = Instant::now();
            if captured > started {
                return Err(unavailable());
            }
            if captured <= self.after {
                return Ok(false);
            }
            self.after = captured;
            let ticket = self.surface.begin(false)?;
            let key = std::mem::take(&mut self.request_key);
            (ticket, started, source.encode(image, key, bitrate_kbps))
        };
        let output = output.map_err(CoordinatorError::Provider)?;
        source.recheck().map_err(CoordinatorError::Provider)?;
        if started.elapsed() >= ENCODE_LIMIT {
            return Err(unavailable());
        }
        match output {
            Output::Pending => {
                self.pending = Some((ticket, started));
                Ok(false)
            }
            Output::Whole { data, independent } => {
                if let Some(pacing) = &mut self.pacing {
                    pacing.completed(started.elapsed());
                }
                self.last_completed = ticket.sequence;
                self.ready = Some(ticket.finish(data, independent));
                Ok(true)
            }
        }
    }

    pub fn deliver<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        receiver: &mut Receiver,
        send: impl FnOnce(&Attachment, u64, &S::Encoded) -> bool,
    ) -> Result<bool, CoordinatorError> {
        let source = self.source.as_mut().ok_or_else(stale)?;
        let picture = self.ready.as_ref().ok_or_else(stale)?;
        // Check the window after the coordinator finishes observing the
        // worker. A target can disappear while that observation is running.
        let mut retire = false;
        let result = receiver.deliver_checked(
            host,
            picture,
            || {
                // Only a failed source check retires everyone's feed. Losing
                // a single recipient's grant or transport retires that visit.
                retire = true;
                source.recheck().map_err(CoordinatorError::Provider)?;
                if self.approved.as_ref().is_some_and(|check| !check()) {
                    return Err(stale());
                }
                retire = false;
                Ok(())
            },
            send,
        );
        if retire {
            self.retire_live(host);
            return result;
        }
        if receiver.needs_keyframe() {
            receiver.input = None;
            if result.is_ok() {
                self.request_keyframe();
            }
        }
        result
    }
}

fn unavailable() -> CoordinatorError {
    CoordinatorError::Provider(ProviderError::Unavailable)
}
