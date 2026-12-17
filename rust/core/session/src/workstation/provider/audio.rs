//! Two independent, owner-only Work audio routes. A route is an exclusive
//! lease on a pinned child endpoint. There is no system-default audio path.

use super::{Coordinator, CoordinatorError, ProviderError, ProviderSession};
use crate::workstation::{
    ActionKind, Attachment, PeripheralClass, Role, Workstation,
    child::{ChildDesktop, ChildProvider, ChildWorker},
};
use rand::{RngCore as _, rngs::OsRng};
use rubylight_wire::work_audio::{BLOCK_EXPIRY, Channel};
pub use rubylight_wire::work_audio::{Block, Direction, Error, Invitation, Request};
use rubylight_wire::work_bind;
use std::time::Instant;
use zeroize::Zeroizing;

fn class(direction: Direction) -> PeripheralClass {
    match direction {
        Direction::Playback => PeripheralClass::Playback,
        Direction::Microphone => PeripheralClass::Microphone,
    }
}

/// Captured by callbacks at subscription time. Never look up a replacement
/// stream by device or direction when processing an old callback.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Link {
    direction: Direction,
    id: [u8; 16],
}

/// The worker must compare these leases to the live endpoint identity and
/// cancel on any change, including transient removal and reappearance.
#[derive(Clone, PartialEq, Eq)]
pub struct Route {
    session: ProviderSession,
    audio: u64,
    devices: u64,
    link: Link,
}

impl Route {
    pub fn session(&self) -> &ProviderSession {
        &self.session
    }

    pub fn leases(&self) -> (u64, u64) {
        (self.audio, self.devices)
    }

    pub fn direction(&self) -> Direction {
        self.link.direction
    }
}

/// A dedicated child-side lease. Dropping it must stop the corresponding
/// operation, flush queued samples and release the endpoint. A worker with
/// thread-affine resources must keep them in the child and return a proxy.
/// Never re-resolve by name or fall back to another device on loss.
pub trait AudioPort: Send {
    /// Returns the original binding only while the endpoint is still pinned.
    fn recheck(&self) -> Result<&Route, ProviderError>;

    /// Return one fresh child playback block. After waiting for the endpoint,
    /// check the original controller immediately before taking samples.
    /// Return None if access ended or no block is ready.
    fn playback(&mut self, authorized: &dyn Fn() -> bool) -> Result<Option<Block>, ProviderError>;

    /// Deliver only to the isolated virtual microphone. Check the live grant
    /// and sample age via the callback immediately before delivery, after
    /// any wait. On expiry or grant loss discard the block synchronously.
    /// The coordinator checks the same sticky grant after this operation.
    /// No deferred writes or retries are permitted.
    fn microphone(
        &mut self,
        block: &Block,
        authorized: &dyn Fn() -> bool,
    ) -> Result<(), ProviderError>;
}

pub trait AudioWorker: ChildWorker {
    /// None means this route is unsupported. An error means a worker or
    /// isolation failure. Opening must not deliver any samples on its own.
    fn open_audio(&mut self, route: &Route) -> Result<Option<Box<dyn AudioPort>>, ProviderError>;
}

struct Bound {
    owner: Attachment,
    route: Route,
    port: Box<dyn AudioPort>,
    channel: Channel,
}

impl Bound {
    fn verify(&self) -> Result<(), ProviderError> {
        if self.port.recheck()? != &self.route {
            return Err(ProviderError::Unavailable);
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Routes {
    playback: Option<Bound>,
    microphone: Option<Bound>,
}

impl Routes {
    fn slot(&mut self, direction: Direction) -> &mut Option<Bound> {
        match direction {
            Direction::Playback => &mut self.playback,
            Direction::Microphone => &mut self.microphone,
        }
    }

    fn get(&mut self, owner: &Attachment, link: Link) -> Result<&mut Bound, Error> {
        self.slot(link.direction)
            .as_mut()
            .filter(|b| b.owner == *owner && b.route.link == link)
            .ok_or(Error::Stale)
    }

    pub(super) fn reconcile(&mut self, live: Option<&Workstation>) {
        for slot in [&mut self.playback, &mut self.microphone] {
            if let Some(b) = slot
                && !live.is_some_and(|ws| {
                    ws.validate_attachment(&b.owner).is_ok()
                        && ws
                            .permissions(&b.owner.device)
                            .is_some_and(|p| p.allows_peripheral(class(b.route.direction())))
                })
            {
                *slot = None;
            }
        }
    }
}

impl<D: ChildDesktop, W: AudioWorker> Coordinator<ChildProvider<D, W>> {
    fn authorize_audio(&mut self, owner: &Attachment, direction: Direction) -> Result<(), Error> {
        if owner.role != Role::Control {
            return Err(Error::Denied);
        }
        let kind = ActionKind::Peripheral(class(direction));
        let queued = self.queue(owner, kind).map_err(|_| Error::Denied)?;
        if self.dispatch(queued).map_err(|_| Error::Unavailable)? != kind {
            return Err(Error::Denied);
        }
        Ok(())
    }

    /// Check the worker and the policy on both sides of each operation.
    /// No captured samples can escape on an uncertain or changed route.
    fn audio_io<T>(
        &mut self,
        owner: &Attachment,
        operation: impl FnOnce(&mut W, &mut Routes, &dyn Fn() -> bool) -> Result<T, ProviderError>,
    ) -> Result<T, Error> {
        let session = self.provider_session.as_ref().ok_or(Error::Unavailable)?;
        let authorized = super::io_authority(
            owner.id,
            self.start_access.as_ref(),
            self.controller.as_ref(),
            self.window_input.as_ref(),
        );
        let result = self.provider.checked(
            session.generation,
            Some(&session.identity),
            |worker, _, pinned| {
                if pinned.is_none() || !authorized() {
                    return Err(ProviderError::Unavailable);
                }
                operation(worker, &mut self.audio, &authorized)
            },
        );
        let Ok(value) = result else {
            self.block_current().map_err(|_| Error::Unavailable)?;
            return Err(Error::Unavailable);
        };
        self.recheck_isolation().map_err(|_| Error::Unavailable)?;
        Ok(value)
    }

    /// The attachment comes from the authenticated stream. A local opt-in
    /// challenge is required independently for each direction.
    pub fn bind_audio(
        &mut self,
        owner: &Attachment,
        request: Request,
    ) -> Result<(Link, Invitation), Error> {
        self.bind_audio_with(owner, request, |id| {
            let mut secret = Zeroizing::new([0u8; 32]);
            OsRng
                .try_fill_bytes(&mut secret[..])
                .map_err(|_| Error::Unavailable)?;
            Channel::pair(
                &mut secret,
                id,
                &owner.workspace_token(),
                owner.generation,
                request,
            )
        })
    }

    /// Called only on the controller's authenticated Work connection. The
    /// caller resolves the attachment and sends the reply on that connection.
    /// A failed write withdraws this exact route before returning.
    pub fn bind_audio_tls(
        &mut self,
        owner: &Attachment,
        tls: &mut work_bind::Server,
        record: &[u8],
        send: impl FnOnce(&work_bind::Response) -> bool,
    ) -> Result<Link, Error> {
        let id = tls.connection_id();
        let binding = tls.receive(&owner.workspace_token(), owner.generation, record)?;
        let work_bind::Request::Audio(request) = binding.request() else {
            return Err(Error::Invalid);
        };
        self.pin_controller(owner, id)?;
        let (link, response) =
            self.bind_audio_with(owner, request, |id| binding.audio(id).map_err(Into::into))?;
        if !send(&response) {
            self.close_audio(owner, link)?;
            return Err(Error::Unavailable);
        }
        Ok(link)
    }

    fn bind_audio_with<T>(
        &mut self,
        owner: &Attachment,
        request: Request,
        issue: impl FnOnce([u8; 16]) -> Result<(Channel, T), Error>,
    ) -> Result<(Link, T), Error> {
        let direction = request.direction;
        if request.challenge == [0; 16] {
            return Err(Error::Invalid);
        }
        self.authorize_audio(owner, direction)?;
        if self.audio.slot(direction).is_some() {
            return Err(Error::Conflict);
        }
        let mut id = [0; 16];
        OsRng
            .try_fill_bytes(&mut id)
            .map_err(|_| Error::Unavailable)?;
        let (channel, invite) = issue(id)?;
        let isolation = self
            .workstation()
            .and_then(Workstation::isolation)
            .ok_or(Error::Unavailable)?;
        let link = Link { direction, id };
        let route = Route {
            session: self.owned_session().cloned().ok_or(Error::Unavailable)?,
            audio: isolation.media.audio_lease,
            devices: isolation.device.device_lease,
            link,
        };
        let port = self
            .audio_io(owner, |worker, _, _| {
                let port = worker.open_audio(&route)?;
                if let Some(port) = &port
                    && port.recheck()? != &route
                {
                    return Err(ProviderError::Unavailable);
                }
                Ok(port)
            })?
            .ok_or(Error::Unavailable)?;
        *self.audio.slot(direction) = Some(Bound {
            owner: owner.clone(),
            route,
            port,
            channel,
        });
        Ok((link, invite))
    }

    pub(in crate::workstation) fn has_audio(&mut self, owner: &Attachment, link: Link) -> bool {
        self.audio.get(owner, link).is_ok()
    }

    /// Validate both pinned ports even during silence. A fresh worker
    /// observation alone cannot detect a lost endpoint handle.
    pub(in crate::workstation) fn check_channel_isolation(
        &mut self,
    ) -> Result<(), CoordinatorError> {
        self.recheck_isolation()?;
        let mut ports = self.audio.playback.iter().chain(&self.audio.microphone);
        if let Err(error) = ports.try_for_each(Bound::verify) {
            self.block_current()?;
            return Err(CoordinatorError::Provider(error));
        }
        Ok(())
    }

    pub fn close_audio(&mut self, owner: &Attachment, link: Link) -> Result<(), Error> {
        self.audio.get(owner, link)?;
        *self.audio.slot(link.direction) = None;
        Ok(())
    }

    pub fn playback(&mut self, owner: &Attachment, link: Link) -> Result<Option<Vec<u8>>, Error> {
        if link.direction != Direction::Playback {
            return Err(Error::Denied);
        }
        self.audio.get(owner, link)?;
        self.authorize_audio(owner, link.direction)?;
        let block = self.audio_io(owner, |_, routes, authorized| {
            let stream = routes
                .get(owner, link)
                .map_err(|_| ProviderError::Unavailable)?;
            stream.verify()?;
            let block = stream.port.playback(authorized)?;
            if block
                .as_ref()
                .is_some_and(|b| b.direction() != Direction::Playback)
            {
                return Err(ProviderError::Unavailable);
            }
            stream.verify()?;
            Ok(block)
        })?;
        let stream = self.audio.get(owner, link)?;
        block.map(|b| stream.channel.seal(&b)).transpose()
    }

    pub fn microphone(
        &mut self,
        owner: &Attachment,
        link: Link,
        record: &[u8],
    ) -> Result<(), Error> {
        self.microphone_since(owner, link, record, Instant::now())
    }

    /// The socket adapter carries the earliest local arrival through partial
    /// reads and coalesced records. Receipt does not imply a device write.
    pub(in crate::workstation) fn microphone_since(
        &mut self,
        owner: &Attachment,
        link: Link,
        record: &[u8],
        started: Instant,
    ) -> Result<(), Error> {
        if link.direction != Direction::Microphone {
            return Err(Error::Denied);
        }
        // Authenticate before touching any worker or endpoint. Even a failed
        // delivery consumes its sequence, so there is no replay after loss.
        let block = self.audio.get(owner, link)?.channel.open(record)?;
        self.authorize_audio(owner, link.direction)?;
        self.audio_io(owner, |_, routes, authorized| {
            let stream = routes
                .get(owner, link)
                .map_err(|_| ProviderError::Unavailable)?;
            stream.verify()?;
            // Consume authenticated late blocks without publishing them or
            // closing a healthy route. Waiting inside the port can also
            // exhaust the remaining budget.
            let fresh = || {
                Instant::now()
                    .checked_duration_since(started)
                    .is_some_and(|age| age < BLOCK_EXPIRY)
            };
            if fresh() {
                stream
                    .port
                    .microphone(&block, &|| authorized() && fresh())?;
            }
            stream.verify()
        })
    }
}
