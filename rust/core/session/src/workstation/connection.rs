//! Private controller loop on a previously admitted Work socket. A delayed
//! callback must present its exact route, even after a same-device rebind.
//! No component of this loop opens a listener or chooses an application.

use super::{
    Attachment,
    child::{ChildDesktop, ChildProvider},
    presentation::{
        bridge::AccessUnit,
        feed::{Feed, WindowSource, input, video::Sender},
    },
    provider::{
        Coordinator,
        audio::{self, AudioWorker},
        clipboard::{self, ClipboardWorker, Format, Revision},
    },
};
use rubylight_wire::work_bind::transport::{ClipboardSend, Delivery, ServerTransport};
pub use rubylight_wire::work_bind::{Error, Route, Service, transport::Event};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const IDLE_CHECK: Duration = Duration::from_millis(500);

#[derive(Clone, Copy)]
enum Link {
    Audio(audio::Link),
    Clipboard(clipboard::Link),
    Input(input::Link),
}

/// The video and file adapters may borrow the transport for their own
/// requests and records. Channel ownership stays with this member.
pub struct Member {
    owner: Attachment,
    socket: ServerTransport,
    channels: BTreeMap<Service, (Route, Link)>,
    checked: Instant,
    copy: Option<(ClipboardSend, Format)>,
    delegate_webauthn: bool,
}

impl Member {
    /// Resolve file offers only on this member’s active clipboard binding.
    pub fn clipboard_link(&self) -> Option<clipboard::Link> {
        match self.channels.get(&Service::Clipboard)?.1 {
            Link::Clipboard(link) => Some(link),
            _ => None,
        }
    }

    pub fn transport(&mut self) -> &mut ServerTransport {
        &mut self.socket
    }

    /// Return authenticated WebAuthn deliveries to the host's DVC adapter.
    /// The adapter owns the route and must consume each pending RWBN request
    /// via respond(), including refusals. Other callers still refuse by default.
    pub fn delegate_webauthn(&mut self) {
        self.delegate_webauthn = self.owner.role == super::Role::Control;
    }

    fn link(&self, route: &Route) -> Result<Link, Error> {
        self.channels
            .get(&route.service())
            .filter(|(r, _)| r == route)
            .map(|(_, link)| *link)
            .ok_or(Error::Stale)
    }
}

impl<D: ChildDesktop, W: AudioWorker + ClipboardWorker> Coordinator<ChildProvider<D, W>> {
    pub fn open_channels(
        &mut self,
        owner: &Attachment,
        socket: ServerTransport,
    ) -> Result<Member, Error> {
        if !socket.matches(&owner.workspace_token(), owner.generation) {
            return Err(Error::Denied);
        }
        self.check_live_grant().map_err(|_| Error::Denied)?;
        self.pin_controller(owner, socket.connection_id())?;
        Ok(Member {
            owner: owner.clone(),
            socket,
            channels: BTreeMap::new(),
            checked: Instant::now(),
            copy: None,
            delegate_webauthn: false,
        })
    }

    /// Retire the entire attachment on socket failure, including video and
    /// any deferred input. The provider may stay alive for a later resume.
    pub fn close_channels(&mut self, member: &mut Member) -> Result<(), Error> {
        let id = member.socket.connection_id();
        member.socket.close();
        member.channels.clear();
        member.copy = None;
        self.member_lost(&id)
            .map(|_| ())
            .map_err(|_| Error::Unavailable)
    }

    fn checked_io<T>(&mut self, member: &mut Member, result: Result<T, Error>) -> Result<T, Error> {
        if member.socket.connection_id().strong_count() == 0 {
            self.close_channels(member)?;
            return Err(Error::Unavailable);
        }
        result
    }

    fn uncertain_worker_release<T>(&mut self, member: &mut Member) -> Result<T, Error> {
        // A missing acknowledgement cannot be treated as a normal stop.
        // Fence the member even if the coordinator has to retry cleanup.
        let blocked = self.provider_lost();
        self.close_channels(member)?;
        blocked.map_err(|_| Error::Unavailable)?;
        Err(Error::Unavailable)
    }

    fn retire_channel(&mut self, member: &mut Member, route: &Route) -> Result<(), Error> {
        let link = member.link(route)?;
        member.channels.remove(&route.service());
        // A permission change may already have retired the local endpoint.
        match link {
            Link::Audio(link) => {
                let _ = self.close_audio(&member.owner, link);
            }
            Link::Clipboard(link) => {
                member.copy = None;
                let _ = self.close_clipboard(&member.owner, link);
            }
            Link::Input(link) => {
                if let Some(lease) = self.window_input.as_ref()
                    && lease.close(link) == Err(input::Error::Unavailable)
                {
                    return self.uncertain_worker_release(member);
                }
            }
        }
        Ok(())
    }

    pub fn stop_channel(&mut self, member: &mut Member, route: &Route) -> Result<(), Error> {
        self.retire_channel(member, route)?;
        let result = member.socket.stop(route);
        self.checked_io(member, result)
    }

    fn check_member(&mut self, member: &mut Member) -> Result<(), Error> {
        if let Err(error) = member.socket.check_deadline() {
            self.close_channels(member)?;
            return Err(error);
        }
        if self.check_live_grant().is_err()
            || self
                .pin_controller(&member.owner, member.socket.connection_id())
                .is_err()
        {
            self.close_channels(member)?;
            return Err(Error::Stale);
        }
        Ok(())
    }

    /// Run synchronously on local device, privacy or grant notifications.
    /// A lost isolation boundary fences the whole member. A narrower grant
    /// retires only the subscriptions the coordinator withdrew.
    pub fn sync_channels(&mut self, member: &mut Member) -> Result<(), Error> {
        self.check_member(member)?;
        if self.check_channel_isolation().is_err() {
            self.close_channels(member)?;
            return Err(Error::Unavailable);
        }
        // Focus may have changed in the child while Nightjar was idle.
        // Only a confirmed release can leave sharing and video attached.
        if let Some((route, Link::Input(link))) = member.channels.get(&Service::Input)
            && let Some(lease) = self.window_input.as_ref()
        {
            match lease.recheck(*link) {
                Ok(true) => {}
                Ok(false) => {
                    let retired = route.clone();
                    self.stop_channel(member, &retired)?;
                }
                Err(_) => return self.uncertain_worker_release(member),
            }
            self.check_member(member)?;
        }
        member.checked = Instant::now();
        self.reconcile_channels(member)
    }

    fn reconcile_channels(&mut self, member: &mut Member) -> Result<(), Error> {
        let mut retired = Vec::new();
        for (route, link) in member.channels.values() {
            let present = match *link {
                Link::Audio(link) => self.has_audio(&member.owner, link),
                Link::Clipboard(link) => self.has_clipboard(&member.owner, link),
                Link::Input(link) => self.window_input.as_ref().is_some_and(|l| l.contains(link)),
            };
            if !present {
                retired.push(route.clone());
            }
        }
        for route in retired {
            self.stop_channel(member, &route)?;
        }
        Ok(())
    }

    /// Process one record. Only the local video selection supplies a target.
    /// The expected clipboard revision also comes from the local receiver.
    /// Poll with wait=false on idle ticks so a partial record cannot delay
    /// release. A changed destination invalidates this paste. Keep blocking
    /// I/O off the UI thread and outside shared host locks.
    pub fn serve_channels<S: WindowSource<Encoded = AccessUnit>>(
        &mut self,
        member: &mut Member,
        target: Option<(&mut Sender, &mut Feed<S>)>,
        destination: Option<Revision>,
        wait: bool,
    ) -> Result<Option<Event>, Error> {
        if member.checked.elapsed() >= IDLE_CHECK {
            self.sync_channels(member)?;
        } else {
            self.check_member(member)?;
            self.reconcile_channels(member)?;
        }
        let read = member.socket.delivery_at(wait, destination);
        let Some(record) = self.checked_io(member, read)? else {
            return Ok(None);
        };
        let destination = record.clipboard;
        let record_started = record.started;
        let event = match record.data {
            Delivery::Binding(Service::WebAuthn, bytes) if member.delegate_webauthn => {
                Event::Other(bytes)
            }
            Delivery::Data(route, bytes)
                if member.delegate_webauthn && route.service() == Service::WebAuthn =>
            {
                Event::Other(bytes)
            }
            Delivery::Stopped(route)
                if member.delegate_webauthn && route.service() == Service::WebAuthn =>
            {
                Event::Stopped(route)
            }
            Delivery::Binding(service, _) => {
                let owner = &member.owner;
                let bound = member.socket.respond(|tls, bytes, send| {
                    let mut reject = || -> Result<Link, Error> {
                        tls.receive(&owner.workspace_token(), owner.generation, bytes)?;
                        Err(Error::Denied)
                    };
                    if member.channels.contains_key(&service) {
                        return reject();
                    }
                    match service {
                        Service::Playback | Service::Microphone => self
                            .bind_audio_tls(owner, tls, bytes, |reply| send(reply))
                            .map(Link::Audio)
                            .map_err(|_| Error::Denied),
                        Service::Clipboard => self
                            .bind_clipboard_tls(owner, tls, bytes, |reply| send(reply))
                            .map(Link::Clipboard)
                            .map_err(|_| Error::Denied),
                        Service::Input => {
                            let Some((sender, feed)) = target else {
                                return reject();
                            };
                            sender
                                .bind_input_tls(self, feed, tls, bytes, |reply| send(reply))
                                .map(Link::Input)
                                .map_err(|_| Error::Denied)
                        }
                        Service::WebAuthn => reject(),
                    }
                });
                match self.checked_io(member, bound) {
                    Ok(link) => {
                        self.check_member(member)?;
                        let route = member.socket.route(service).ok_or(Error::Invalid)?.clone();
                        member.channels.insert(service, (route.clone(), link));
                        Event::Bound(route)
                    }
                    Err(Error::Denied) => {
                        self.check_member(member)?;
                        Event::Refused(service)
                    }
                    Err(error) => return Err(error),
                }
            }
            Delivery::Stopped(route) => {
                self.retire_channel(member, &route)?;
                Event::Stopped(route)
            }
            Delivery::Data(route, record) => {
                let delivered = match member.link(&route)? {
                    Link::Audio(link) => self
                        .microphone_since(&member.owner, link, &record, record_started)
                        .is_ok(),
                    Link::Clipboard(link) => destination.is_some_and(|expected| {
                        self.paste_clipboard(&member.owner, link, expected, &record)
                            .is_ok()
                    }),
                    Link::Input(link) => match target
                        .map(|(sender, feed)| sender.dispatch_input(self, feed, link, &record))
                    {
                        Some(Ok(input::Outcome::Delivered)) => true,
                        Some(Err(input::Error::Unavailable)) => {
                            return self.uncertain_worker_release(member);
                        }
                        _ => false,
                    },
                };
                if delivered {
                    Event::Received(route)
                } else {
                    self.check_member(member)?;
                    self.stop_channel(member, &route)?;
                    Event::Stopped(route)
                }
            }
            Delivery::Superseded => Event::Superseded,
            Delivery::Other(bytes) => Event::Other(bytes),
        };
        Ok(Some(event))
    }

    pub fn send_playback(&mut self, member: &mut Member, route: &Route) -> Result<bool, Error> {
        let Link::Audio(link) = member.link(route)? else {
            return Err(Error::Invalid);
        };
        if route.service() != Service::Playback {
            return Err(Error::Invalid);
        }
        self.check_member(member)?;
        if member.socket.clipboard_write_pending() {
            return Ok(false);
        }
        let record = match self.playback(&member.owner, link) {
            Ok(Some(record)) => record,
            Ok(None) => return Ok(false),
            Err(_) => {
                self.check_member(member)?;
                self.stop_channel(member, route)?;
                return Err(Error::Unavailable);
            }
        };
        let result = member.socket.send(&record);
        self.checked_io(member, result)?;
        Ok(true)
    }

    /// Seal a single revision without performing socket I/O. Refuse a busy
    /// queue before entering the worker or advancing its clipboard sequence.
    pub fn queue_clipboard(
        &mut self,
        member: &mut Member,
        route: &Route,
        revision: Revision,
        format: Format,
    ) -> Result<(), Error> {
        let Link::Clipboard(link) = member.link(route)? else {
            return Err(Error::Invalid);
        };
        self.check_member(member)?;
        let ready = member.socket.can_queue_clipboard(route);
        self.checked_io(member, ready)?;
        let record = self.copy_clipboard(&member.owner, link, revision, format);
        self.check_member(member)?;
        let record = record.map_err(|_| Error::Denied)?;
        let ticket = member.socket.queue_clipboard(route, record);
        member.copy = Some((self.checked_io(member, ticket)?, format));
        Ok(())
    }

    /// Drive one outbound piece after checking live isolation and access.
    /// On local withdrawal discard the rest of the copy before the stop.
    pub fn flush_clipboard(&mut self, member: &mut Member, route: &Route) -> Result<bool, Error> {
        let Link::Clipboard(link) = member.link(route)? else {
            return Err(Error::Invalid);
        };
        if !route.interleaved() || member.copy.is_none() {
            return Err(Error::Stale);
        }
        self.sync_channels(member)?;
        let (ticket, format) = member.copy.as_ref().ok_or(Error::Stale)?;
        if self
            .authorize_clipboard(&member.owner, link, true, *format == Format::Files)
            .is_err()
        {
            self.check_member(member)?;
            self.stop_channel(member, route)?;
            return Err(Error::Denied);
        }
        let result = member.socket.flush_clipboard(route, ticket);
        let done = self.checked_io(member, result)?;
        if done {
            member.copy = None;
        }
        Ok(done)
    }

    pub fn send_clipboard(
        &mut self,
        member: &mut Member,
        route: &Route,
        revision: Revision,
        format: Format,
    ) -> Result<(), Error> {
        let Link::Clipboard(link) = member.link(route)? else {
            return Err(Error::Invalid);
        };
        if route.interleaved() {
            return Err(Error::Denied);
        }
        self.check_member(member)?;
        let record = self.copy_clipboard(&member.owner, link, revision, format);
        self.check_member(member)?;
        let record = record.map_err(|_| Error::Denied)?;
        let result = member.socket.send(&record);
        self.checked_io(member, result)
    }
}
