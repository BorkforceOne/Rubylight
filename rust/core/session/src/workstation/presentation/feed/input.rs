//! Ordered controller input for a single verified application feed. The feed,
//! receiver and coordinator can each close the same endpoint independently.

use super::{
    ActionKind, Coordinator, CoordinatorPhase, Feed, ProviderError, Receiver, Role, WindowSource,
    WorkstationProvider,
};
use rand::{RngCore as _, rngs::OsRng};
use rubylight_wire::work_bind;
use rubylight_wire::work_input::Channel;
pub use rubylight_wire::work_input::{Error, Event, Invitation, Request};
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};
use zeroize::Zeroizing;

/// A worker-owned input route to the one window captured by this source.
/// Recheck identity, bounds and focus at the actual point of delivery. Refuse
/// unknown targets without using a different device, HWND or desktop. Drop
/// must clear held state at this endpoint even after focus or connection loss.
/// Never send release events to whichever window happens to have focus now.
pub trait Endpoint: Send {
    /// Query the existing endpoint without generating input. False retires
    /// the binding. A remote endpoint may return false only after the worker
    /// has confirmed release. Uncertain outcomes are errors.
    fn recheck_input(&mut self) -> Result<bool, ProviderError>;

    /// False means no event was applied. A failure is an uncertain outcome
    /// and permanently retires the route. No operation may be retried.
    fn deliver(&mut self, event: Event) -> Result<bool, ProviderError>;

    /// Confirm an explicit release. A remote endpoint must wait for its
    /// worker's acknowledgement or abandon the connection on error. Local
    /// endpoints clear their held state synchronously when dropped.
    fn close(self: Box<Self>) -> Result<(), ProviderError> {
        drop(self);
        Ok(())
    }
}

/// Opaque handle for one local transport callback. It is not a wire credential.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Link([u8; 16]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Delivered,
    Released,
}

struct Binding {
    link: Link,
    channel: Channel,
    endpoint: Box<dyn Endpoint>,
    application: Option<u64>,
}

// Exactly three handles per binding. None may outlive the authority of the
// other two. Never hold this lock over a coordinator or provider recheck.
pub(in crate::workstation) struct Lease(Arc<Slot>);

struct Slot {
    binding: Mutex<Option<Binding>>,
    // A feed or receiver can disappear before the next coordinator call.
    // Remember failed closes even after the endpoint itself is gone.
    release_failed: AtomicBool,
}

impl Lease {
    pub(in crate::workstation) fn uncertain(&self) -> bool {
        self.0.release_failed.load(Ordering::Acquire) || self.0.binding.is_poisoned()
    }

    /// A delayed check for a retired link must never query its replacement.
    pub(in crate::workstation) fn recheck(&self, link: Link) -> Result<bool, ProviderError> {
        let mut slot = self
            .0
            .binding
            .lock()
            .map_err(|_| ProviderError::Unavailable)?;
        if self.uncertain() {
            return Err(ProviderError::Unavailable);
        }
        let Some(binding) = slot.as_mut().filter(|binding| binding.link == link) else {
            return Ok(false);
        };
        binding.endpoint.recheck_input()
    }

    pub(in crate::workstation) fn contains(&self, link: Link) -> bool {
        self.0
            .binding
            .lock()
            .is_ok_and(|slot| slot.as_ref().is_some_and(|b| b.link == link))
    }

    // Serialize the one worker close with every other holder. Removing the
    // binding alone is insufficient until the worker replies. No holder
    // retries a failed or possibly applied close.
    fn release(&self, expected: Option<Link>) -> Result<(), Error> {
        let mut slot = self.0.binding.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(link) = expected
            && slot.as_ref().is_none_or(|b| b.link != link)
        {
            return Err(Error::Stale);
        }
        if let Some(binding) = slot.take()
            && binding.endpoint.close().is_err()
        {
            self.0.release_failed.store(true, Ordering::Release);
        }
        if self.uncertain() {
            Err(Error::Unavailable)
        } else {
            Ok(())
        }
    }

    pub(in crate::workstation) fn close(&self, link: Link) -> Result<(), Error> {
        self.release(Some(link))
    }

    /// An owner transition must wait for the worker's release reply. Only
    /// the coordinator holds the current lease, so no stream lookup is needed.
    pub(in crate::workstation) fn retire(active: &mut Option<Self>) -> Result<(), ProviderError> {
        active.take().map_or(Ok(()), |lease| {
            lease.release(None).map_err(|_| ProviderError::Unavailable)
        })
    }

    fn active(&self) -> bool {
        self.0
            .binding
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
            || self.uncertain()
    }

    pub(in crate::workstation) fn application(&self) -> Option<u64> {
        self.0
            .binding
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()?
            .application
    }

    fn same(&self, other: Option<&Lease>) -> bool {
        other.is_some_and(|other| Arc::ptr_eq(&self.0, &other.0))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let _ = self.release(None);
    }
}

impl<S: WindowSource> Feed<S> {
    fn authorize_input<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        receiver: &Receiver,
        picture: u64,
    ) -> Result<(), Error> {
        let owner = &receiver.attachment;
        if owner.role != Role::Control || owner != &self.surface.publisher {
            return Err(Error::Denied);
        }
        // A later picture may already be on the way. Accept only the last
        // 128 continuous deliveries through this exact receiver, and never
        // cross a keyframe reset. A static desktop may stay idle indefinitely.
        if !Weak::ptr_eq(&receiver.source, &Arc::downgrade(&self.surface.active))
            || !self.surface.active.load(Ordering::Acquire)
            || host.owned_session() != Some(&self.surface.provider)
            || host.phase() != CoordinatorPhase::Active
            || receiver.needs_keyframe
            || receiver.continuous_from == 0
            || picture < receiver.continuous_from
            || picture > receiver.floor
            || receiver.floor != self.last_completed
            || receiver.floor - picture >= 128
        {
            return Err(Error::Stale);
        }
        self.check_approval(host).map_err(|_| Error::Denied)?;
        if self.source.as_mut().ok_or(Error::Stale)?.recheck().is_err() {
            self.retire_live(host);
            return Err(Error::Unavailable);
        }
        // The worker round trip may have raced a withdrawal. The final
        // live grant check must follow it and precede delivery.
        let action = host
            .queue(owner, ActionKind::Input)
            .map_err(|_| Error::Denied)?;
        if host.dispatch(action).map_err(|_| Error::Unavailable)? != ActionKind::Input {
            return Err(Error::Denied);
        }
        self.check_approval(host).map_err(|_| Error::Denied)
    }

    fn after_input<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        receiver: &Receiver,
    ) -> Result<(), Error> {
        host.recheck_isolation().map_err(|_| Error::Unavailable)?;
        self.check_approval(host).map_err(|_| Error::Denied)?;
        host.workstation()
            .ok_or(Error::Stale)?
            .validate_attachment(&receiver.attachment)
            .map_err(|_| Error::Denied)
    }

    /// The caller resolves the receiver from its authenticated media path.
    /// No identifier in the client record can select a target on the host.
    pub fn bind_input<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        receiver: &mut Receiver,
        request: Request,
    ) -> Result<(Link, Invitation), Error> {
        let token = receiver.attachment.workspace_token();
        let generation = receiver.attachment.generation;
        self.bind_input_with(host, receiver, request, |id| {
            let mut secret = Zeroizing::new([0u8; 32]);
            OsRng
                .try_fill_bytes(&mut secret[..])
                .map_err(|_| Error::Unavailable)?;
            Channel::pair(&mut secret, id, &token, generation, request)
        })
    }

    /// Called only on the controller's authenticated Work connection. The
    /// caller resolves the attachment and sends the reply on that connection.
    /// A failed write withdraws this exact route before returning.
    pub fn bind_input_tls<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        receiver: &mut Receiver,
        tls: &mut work_bind::Server,
        record: &[u8],
        send: impl FnOnce(&work_bind::Response) -> bool,
    ) -> Result<Link, Error> {
        let id = tls.connection_id();
        let binding = tls.receive(
            &receiver.attachment.workspace_token(),
            receiver.attachment.generation,
            record,
        )?;
        let work_bind::Request::Input(request) = binding.request() else {
            return Err(Error::Invalid);
        };
        host.pin_controller(&receiver.attachment, id)?;
        let (link, response) = self.bind_input_with(host, receiver, request, |id| {
            binding.input(id).map_err(Into::into)
        })?;
        if !send(&response) {
            self.disconnect_input(link)?;
            return Err(Error::Unavailable);
        }
        Ok(link)
    }

    fn bind_input_with<T, P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        receiver: &mut Receiver,
        request: Request,
        issue: impl FnOnce([u8; 16]) -> Result<(Channel, T), Error>,
    ) -> Result<(Link, T), Error> {
        if request.challenge == [0; 16] || request.first_picture == 0 {
            return Err(Error::Invalid);
        }
        if receiver.attachment.role != Role::Control {
            return Err(Error::Denied);
        }
        if receiver.window_key() != (request.window, request.incarnation) {
            return Err(Error::Stale);
        }
        self.authorize_input(host, receiver, request.first_picture)?;
        if [&self.input, &receiver.input, &host.window_input]
            .into_iter()
            .any(|slot| slot.as_ref().is_some_and(Lease::active))
        {
            return Err(Error::Conflict);
        }
        let mut id = [0; 16];
        OsRng
            .try_fill_bytes(&mut id)
            .map_err(|_| Error::Unavailable)?;
        let (channel, invite) = issue(id)?;
        let source = self.source.as_mut().ok_or(Error::Stale)?;
        let application = source.application_id();
        let result = source.open_input().and_then(|endpoint| {
            source.recheck()?;
            Ok(endpoint)
        });
        let Ok(endpoint) = result else {
            self.retire_live(host);
            return Err(Error::Unavailable);
        };
        self.after_input(host, receiver)?;
        let link = Link(id);
        let slot = Arc::new(Slot {
            binding: Mutex::new(Some(Binding {
                link,
                channel,
                endpoint: endpoint.ok_or(Error::Unavailable)?,
                application,
            })),
            release_failed: AtomicBool::new(false),
        });
        self.input = Some(Lease(slot.clone()));
        receiver.input = Some(Lease(slot.clone()));
        host.window_input = Some(Lease(slot));
        Ok((link, invite))
    }

    /// Stop a cancelled negotiation or a lost input transport while video
    /// continues. A delayed callback must never close a newer input route.
    pub fn disconnect_input(&mut self, link: Link) -> Result<(), Error> {
        let lease = self.input.as_ref().ok_or(Error::Stale)?;
        if let Err(error) = lease.close(link) {
            if error == Error::Unavailable {
                self.retire();
            }
            return Err(error);
        }
        self.input = None;
        if let Some(pacing) = &mut self.pacing {
            pacing.input();
        }
        Ok(())
    }

    /// A valid binding consumes each record exactly once. A failed submission
    /// closes it synchronously, including any held keys or captured buttons.
    pub fn dispatch_input<P: WorkstationProvider>(
        &mut self,
        host: &mut Coordinator<P>,
        receiver: &Receiver,
        link: Link,
        packet: &[u8],
    ) -> Result<Outcome, Error> {
        let lease = self.input.as_ref().ok_or(Error::Stale)?;
        if !lease.same(host.window_input.as_ref()) || !lease.same(receiver.input.as_ref()) {
            return Err(Error::Stale);
        }
        let slot = lease.0.clone();
        let decoded = {
            let mut guard = slot.binding.lock().map_err(|_| Error::Unavailable)?;
            let bound = guard
                .as_mut()
                .filter(|b| b.link == link)
                .ok_or(Error::Stale)?;
            bound.channel.open(packet)
        };
        let result = decoded.and_then(|(picture, event)| {
            if event == Event::Release {
                self.disconnect_input(link)?;
                return Ok(Outcome::Released);
            }
            self.authorize_input(host, receiver, picture)?;
            let source = self.source.as_mut().ok_or(Error::Stale)?;
            let delivered = slot
                .binding
                .lock()
                .map_err(|_| ProviderError::Unavailable)
                .and_then(|mut guard| {
                    let bound = guard.as_mut().ok_or(ProviderError::Unavailable)?;
                    bound.endpoint.deliver(event)
                })
                .and_then(|sent| {
                    source.recheck()?;
                    Ok(sent)
                });
            let Ok(delivered) = delivered else {
                self.retire_live(host);
                return Err(Error::Unavailable);
            };
            self.after_input(host, receiver)?;
            if !delivered {
                return Err(Error::Denied);
            }
            Ok(Outcome::Delivered)
        });
        if result == Ok(Outcome::Delivered)
            && let Some(pacing) = &mut self.pacing
        {
            pacing.input();
        }
        // Even a record rejected locally may follow a held key or button.
        // Drop cannot report a lost release acknowledgement. Close the exact
        // route explicitly and give uncertain cleanup precedence over refusal.
        if result.is_err()
            && let Some(lease) = self.input.take()
            && lease.close(link) == Err(Error::Unavailable)
        {
            self.retire_live(host);
            return Err(Error::Unavailable);
        }
        result
    }
}
