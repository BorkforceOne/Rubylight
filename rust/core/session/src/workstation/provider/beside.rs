//! Open a window of Work while the pictures of the others go on.
//!
//! Every picture needs the coordinator for a moment. The worker takes some hundred
//! milliseconds to choose a window and to start its video, and whoever kept the coordinator
//! for that long stopped them all. So these two steps run with the provider alone.
//!
//! What was true before a step may be wrong after it: somebody can lock the PC, withdraw the
//! program or take over meanwhile. That is why every step ends with a full check of its own
//! before anybody else gets the provider, and why everything the window needs is asked again
//! before it is handed out. It shows nothing until then.

use super::{
    AccessUnit, Application, Attachment, ChildProvider, ChildWorker, Coordinator, CoordinatorError,
    CoordinatorPhase, Feed, ProviderError, Refusal, Selection, SupervisedDesktop, Surface,
    VideoLauncher, WindowSource, WorkstationProvider, watch::Look,
};
use crate::workstation::presentation::bridge::Reserved;
use butterpollo_media_policy::workstation::playback::PLAYBACK_FENCE_BOUND;
use std::{
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// A step begins this soon after a good check. The pictures then go on for the rest of
/// [`PLAYBACK_FENCE_BOUND`] without a check, and that is longer than most steps take.
const CALM: Duration = Duration::from_millis(30);
const PAUSE: Duration = Duration::from_millis(2);

type Guard<'a, P> = MutexGuard<'a, Coordinator<P>>;

fn locked<P: WorkstationProvider>(
    shared: &Mutex<Coordinator<P>>,
) -> Result<Guard<'_, P>, CoordinatorError> {
    shared
        .lock()
        .map_err(|_| CoordinatorError::Provider(ProviderError::Unavailable))
}

impl<P: WorkstationProvider + Send + 'static> Coordinator<P> {
    /// Run `step` for this member with the provider alone, and a full check right after it.
    pub(super) fn beside<'a, T>(
        shared: &'a Mutex<Self>,
        publisher: &Attachment,
        step: impl FnOnce(&mut P, Surface) -> Result<T, ProviderError>,
    ) -> Result<(Guard<'a, P>, T), CoordinatorError> {
        locked(shared)?.keep_isolation_watched()?;
        let until = Instant::now() + PLAYBACK_FENCE_BOUND;
        let (surface, provider, gate) = loop {
            let mut host = locked(shared)?;
            host.recent_isolation()?;
            let now = Instant::now();
            if now >= until || host.playback_gate.is_valid_within(now, CALM) {
                let surface = Surface::open(&mut *host, publisher, publisher.presentation)?;
                break (surface, host.provider.clone(), host.playback_gate.clone());
            }
            drop(host);
            std::thread::sleep(PAUSE);
        };
        let session = surface.provider.clone();
        let (done, look) = {
            let mut provider = provider.get();
            let done = step(&mut provider, surface);
            (done, Look::take(&mut *provider, &session, &gate))
        };
        let mut host = locked(shared)?;
        if host.phase != CoordinatorPhase::Active
            || host.provider_session.as_ref() != Some(&session)
        {
            // What was found belongs to a session that is over.
            return Err(CoordinatorError::Policy(Refusal::StaleAttachment));
        }
        host.hear(look)?;
        Ok((host, done.map_err(CoordinatorError::Provider)?))
    }

    /// Start a window's video in this way. Whoever the window is for may have left meanwhile.
    pub(super) fn open_beside<S: WindowSource>(
        shared: &Mutex<Self>,
        publisher: &Attachment,
        application: Option<u64>,
        start: impl FnOnce(&mut P, Reserved, Surface) -> Result<Feed<S>, ProviderError>,
    ) -> Result<Feed<S>, CoordinatorError> {
        let lease = locked(shared)?
            .media
            .reserve(publisher, application)
            .map_err(CoordinatorError::Provider)?;
        let (mut host, mut feed) = Self::beside(shared, publisher, |provider, surface| {
            start(provider, lease, surface)
        })?;
        host.follow_grant(publisher, &mut feed);
        feed.validate_live(&mut *host)?;
        Ok(feed)
    }
}

impl<L: VideoLauncher, W: ChildWorker> Coordinator<ChildProvider<SupervisedDesktop<L>, W>>
where
    ChildProvider<SupervisedDesktop<L>, W>: Send + 'static,
{
    /// [`Self::select_running_window`] for whoever doesn't hold the coordinator.
    pub fn select_window_beside(
        shared: &Mutex<Self>,
        publisher: &Attachment,
        application: Application,
    ) -> Result<Selection, CoordinatorError> {
        Self::beside(shared, publisher, |provider, surface| {
            provider.select_video(&surface, application)
        })
        .map(|(_, selection)| selection)
    }

    /// [`Self::open_window`] for whoever doesn't hold the coordinator.
    pub fn open_window_beside(
        shared: &Mutex<Self>,
        publisher: &Attachment,
        selection: Selection,
    ) -> Result<Feed<impl WindowSource<Encoded = AccessUnit> + use<L, W>>, CoordinatorError> {
        let application = selection.application_id();
        Self::open_beside(
            shared,
            publisher,
            application,
            |provider, lease, surface| provider.video(lease, selection, surface),
        )
    }
}
