//! Dedicated Work mTLS endpoint. No HTTP, guest, gaming or plaintext
//! fallback. Frame limits, partial reads, channel sequence and key derivation
//! belong to the shared Work transport.
mod webauthn;
use super::{
    runtime::{Engine, Live, access_path},
    worker::FileRequest,
};
use crate::state::Shared;
use butterpollo_session::workstation::{
    Attachment, Role,
    child::ChildDesktop,
    connection::{Event, Service},
    presentation::{
        bridge::AccessUnit,
        feed::{Feed, WindowSource, video},
    },
    provider::{CoordinatorPhase, clipboard},
    supervisor::{SupervisedDesktop, VideoLauncher},
    transfer::service,
};
use rubylight_wire::work_bind::{self, transport::ServerTransport};
use rubylight_wire::work_webauthn::CancelReason;
use rustls::{ServerConnection, StreamOwned};
use std::{
    net::{TcpListener, TcpStream},
    sync::{Arc, atomic::Ordering, mpsc},
    time::{Duration, Instant},
};

const FIRST_MESSAGE_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_CONTROL_BURST: usize = 16;
const CLIPBOARD_POLL_INTERVAL: Duration = Duration::from_millis(25);
/// Cumulative wall-clock budget for writing all `RWVD` records of one picture
/// so a slow/stalled peer cannot renew a fresh 15 s socket timeout per fragment.
const VIDEO_PICTURE_SEND_BUDGET: Duration = Duration::from_secs(2);

pub(super) type Stream = StreamOwned<ServerConnection, TcpStream>;

pub(super) fn prepare(
    h: &Shared,
    socket: TcpListener,
    runtime: &Arc<super::WorkstationRuntime>,
) -> anyhow::Result<(mpsc::Sender<()>, std::thread::JoinHandle<()>)> {
    socket.set_nonblocking(true)?;
    let config = crate::tls::work_config(h)?;
    let host = Arc::downgrade(h);
    let (tx, rx) = mpsc::channel();
    let listening = runtime.listening.clone();
    let instance = Arc::downgrade(runtime);
    let handle = std::thread::Builder::new()
        .name("work-listener".into())
        .spawn(move || {
            if rx.recv().is_err() {
                return;
            }
            let slots = Arc::new(tokio::sync::Semaphore::new(32));
            let mut next = Instant::now();
            while let Some(h) = host.upgrade() {
                if !listening.load(Ordering::Acquire)
                    || h.stop.load(Ordering::Acquire)
                    || h.restart.load(Ordering::Acquire)
                {
                    break;
                }
                if Instant::now() >= next {
                    if let Some(r) = instance.upgrade() {
                        r.tick(&h)
                    }
                    next = Instant::now() + Duration::from_millis(250);
                }
                match socket.accept() {
                    Ok((tcp, peer)) => {
                        let Ok(slot) = slots.clone().try_acquire_owned() else {
                            continue;
                        };
                        let instance = instance.clone();
                        let config = config.clone();
                        let _ = std::thread::Builder::new()
                            .name("work-member".into())
                            .spawn(move || {
                                let _slot = slot;
                                let Some(stream) = handshake(tcp, config) else {
                                    return;
                                };
                                let Some(cert) = stream
                                    .conn
                                    .peer_certificates()
                                    .and_then(|certs| certs.first())
                                else {
                                    return;
                                };
                                let Some(client) = h
                                    .paired
                                    .read()
                                    .ok()
                                    .and_then(|p| p.client_by_certificate(cert).cloned())
                                else {
                                    return;
                                };
                                if let Some(r) = instance.upgrade() {
                                    r.accept(&h, client, access_path(peer), stream)
                                }
                            });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(20))
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(200)),
                }
            }
        })?;
    Ok((tx, handle))
}
fn handshake(mut tcp: TcpStream, config: Arc<rustls::ServerConfig>) -> Option<Stream> {
    let mut tls = ServerConnection::new(config).ok()?;
    tcp.set_nonblocking(true).ok()?;
    let until = Instant::now() + Duration::from_secs(8);
    while tls.is_handshaking() || tls.wants_write() {
        if Instant::now() >= until {
            return None;
        }
        match tls.complete_io(&mut tcp) {
            Ok((0, 0)) => return None,
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(2))
            }
            Err(_) => return None,
        }
    }
    (tls.alpn_protocol() == Some(work_bind::ALPN)
        && tls.protocol_version() == Some(rustls::ProtocolVersion::TLSv1_3)
        && matches!(
            tls.handshake_kind(),
            Some(rustls::HandshakeKind::Full | rustls::HandshakeKind::FullWithHelloRetryRequest)
        ))
    .then(|| StreamOwned::new(tls, tcp))
}

/// Without a native publisher socket, drive the same approved feed for
/// browser recipients until their last grant or the surface goes away.
pub(super) fn start_browser<L>(
    engine: &Engine<SupervisedDesktop<L>>,
    live: &mut Live<SupervisedDesktop<L>>,
    owner: &Attachment,
    choices: Option<butterpollo_media_policy::workstation::UserChoices>,
) -> Result<(), rubylight_native_api::error::ErrorCode>
where
    L: VideoLauncher<Media = butterpollo_win_io::ipc::WorkstationMedia> + Send + 'static,
    L::Handle: Send,
{
    use rubylight_native_api::error::ErrorCode::TemporarilyUnavailable as Unavailable;
    let services = engine.resources.services.clone();
    let app = services
        .windows(owner, owner)
        .map_err(|_| Unavailable)?
        .into_iter()
        .next()
        .ok_or(Unavailable)?;
    let selection = live
        .select_running_window(owner, app)
        .map_err(|_| Unavailable)?;
    let mut feed = live
        .open_window(owner, selection)
        .map_err(|_| Unavailable)?;
    if let Some(choices) = choices {
        feed.set_choices(choices).map_err(|_| Unavailable)?;
    }
    let mut receiver = feed.subscribe(live, owner).map_err(|_| Unavailable)?;
    let mut active_id = app.id;
    let mut presentation = services.presentation();
    let coordinator = engine.live.clone();
    let owner = owner.clone();
    std::thread::Builder::new()
        .name("work-browser-video".into())
        .spawn(move || {
            while services.browser_pending(&owner) {
                let current = services.presentation();
                if current != presentation {
                    let Ok(mut live) = coordinator.lock() else {
                        break;
                    };
                    let Some(app) = services
                        .windows(&owner, &owner)
                        .ok()
                        .and_then(|v| v.first().copied())
                    else {
                        break;
                    };
                    if app.id != active_id {
                        let Ok(selection) = live.select_running_window(&owner, app) else {
                            break;
                        };
                        let Ok(mut next) = live.open_window(&owner, selection) else {
                            break;
                        };
                        if let Some(choices) = choices
                            && next.set_choices(choices).is_err()
                        {
                            break;
                        }
                        let Ok(subscription) = next.subscribe(&mut *live, &owner) else {
                            break;
                        };
                        receiver = subscription;
                        feed = next;
                        active_id = app.id;
                    } else {
                        feed.request_keyframe();
                    }
                    presentation = current;
                }
                match feed.advance_unlocked(&*coordinator, u32::MAX) {
                    Ok(true) => {
                        let mut key = false;
                        if feed
                            .deliver_unlocked(&*coordinator, &mut receiver, |member, _, unit| {
                                key = services.browser_video(member, active_id, unit);
                                true
                            })
                            .is_err()
                        {
                            break;
                        }
                        if key {
                            feed.request_keyframe();
                        }
                    }
                    Ok(false) => {}
                    Err(_) => break,
                }
                std::thread::sleep(Duration::from_millis(4));
            }
            if services.browser_pending(&owner) {
                services.interrupt();
            }
        })
        .map_err(|_| Unavailable)?;
    Ok(())
}

/// A viewer subscribes to the publisher's already pinned feeds. Moving the
/// authenticated transport here keeps the sealed sender and its per-viewer
/// key on the capture loop, with no second claim on the same application.
pub(super) struct Publisher {
    owner: Attachment,
    apps: Vec<u64>,
    joins: std::sync::Weak<mpsc::SyncSender<Viewer>>,
}
struct Viewer {
    member: Attachment,
    socket: ServerTransport,
    first: Instant,
    _lease: mpsc::Sender<()>,
}
impl Viewer {
    fn poll<D: ChildDesktop, S: WindowSource<Encoded = AccessUnit>>(
        &mut self,
        live: &std::sync::Mutex<Live<D>>,
        feeds: &mut [Feed<S>],
        senders: &mut Vec<video::Sender>,
    ) -> Result<(), Error> {
        {
            let guard = live.lock().map_err(|_| Error::Unavailable)?;
            if !guard
                .workstation()
                .is_some_and(|s| s.validate_attachment(&self.member).is_ok())
            {
                return Err(Error::Denied);
            }
        }
        if senders.is_empty() && self.first.elapsed() > Duration::from_secs(10) {
            return Err(Error::Stale);
        }
        let Some(record) = self.socket.receive_if_ready()? else {
            return Ok(());
        };
        if !record.starts_with(b"RWBN") || record.get(5) != Some(&5) {
            return Err(Error::Denied);
        }
        let mut tracks = feeds.iter_mut().collect::<Vec<_>>();
        *senders = self
            .socket
            .respond(|tls, r, send| {
                video::subscribe_tls_unlocked(live, &self.member, tls, r, &mut tracks, send)
            })
            .map_err(|_| Error::Denied)?;
        Ok(())
    }
}
/// The installed launcher opens a separate WorkstationMedia pipe for each
/// window and verifies the OS client PID before the feed can be consumed.
pub(super) fn supervised<L: VideoLauncher<Media = butterpollo_win_io::ipc::WorkstationMedia>>(
    engine: &Engine<SupervisedDesktop<L>>,
    h: &Shared,
    member: Attachment,
    socket: ServerTransport,
) {
    let Some((publisher, apps)) = engine.windows(&member) else {
        return;
    };
    let ids = apps.iter().map(|app| app.id).collect::<Vec<_>>();
    if member.role == Role::Viewer {
        let Some(joins) = engine.publisher.lock().ok().and_then(|p| {
            p.as_ref()
                .filter(|p| p.owner == publisher && p.apps == ids)?
                .joins
                .upgrade()
        }) else {
            return;
        };
        let (lease, done) = mpsc::channel();
        if joins
            .try_send(Viewer {
                member,
                socket,
                first: Instant::now(),
                _lease: lease,
            })
            .is_ok()
        {
            drop(joins);
            // Dropping the viewer or the publisher frees its transport and
            // lets Engine::connect run normal per-member cleanup.
            let _ = done.recv();
        }
        return;
    }
    let open = |live: &mut Live<SupervisedDesktop<L>>,
                app: butterpollo_session::workstation::supervisor::Application| {
        let selection = live
            .select_running_window(&publisher, app)
            .map_err(|_| Error::Denied)?;
        let mut feed = live
            .open_window(&publisher, selection)
            .map_err(|_| Error::Unavailable)?;
        let approved = engine.resources.services.clone();
        let owner = publisher.clone();
        if app.reopen.is_some() {
            return Err(Error::Denied);
        }
        feed.bind_provisioned_window(app.id, move || approved.can_stream(&owner, app.id))
            .map_err(|_| Error::Denied)?;
        if let Some(choices) = engine.choices() {
            feed.set_choices(choices).map_err(|_| Error::Unavailable)?;
        }
        Ok(feed)
    };
    let (joins, incoming) = mpsc::sync_channel(32);
    let joins = Arc::new(joins);
    let Ok(mut slot) = engine.publisher.lock() else {
        return;
    };
    *slot = Some(Publisher {
        owner: publisher.clone(),
        apps: ids,
        joins: Arc::downgrade(&joins),
    });
    drop(slot);
    let _ = serve(engine, h, member, socket, open, incoming);
    drop(joins);
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn test_connection<D: ChildDesktop>(
    engine: &Engine<D>,
    h: &Shared,
    member: Attachment,
    socket: ServerTransport,
) {
    use butterpollo_session::workstation::{
        game::audio,
        presentation::{
            Surface,
            feed::{
                InputTarget, Output, StreamFormat, TargetObservation, TargetPin, input,
                video::Topology,
            },
        },
        provider::ProviderError,
    };
    struct BoxedWindow(Box<dyn WindowSource<Image = (), Encoded = AccessUnit> + Send>);
    impl WindowSource for BoxedWindow {
        type Image = ();
        type Encoded = AccessUnit;
        fn stream_format(&self) -> Result<StreamFormat, ProviderError> {
            self.0.stream_format()
        }
        fn workspace_displays(&mut self) -> Result<Topology, ProviderError> {
            self.0.workspace_displays()
        }
        fn recheck(&mut self) -> Result<(), ProviderError> {
            self.0.recheck()
        }
        fn observe_target(
            &mut self,
            target: InputTarget,
        ) -> Result<TargetObservation, ProviderError> {
            self.0.observe_target(target)
        }
        fn pin_target(&mut self, target: InputTarget) -> Result<Option<TargetPin>, ProviderError> {
            self.0.pin_target(target)
        }
        fn application_id(&self) -> Option<u64> {
            self.0.application_id()
        }
        fn game_audio(
            &mut self,
            format: audio::Format,
        ) -> Result<Option<audio::Packet>, ProviderError> {
            self.0.game_audio(format)
        }
        fn open_input(&mut self) -> Result<Option<Box<dyn input::Endpoint>>, ProviderError> {
            self.0.open_input()
        }
        fn acquire(&mut self) -> Result<Option<(Instant, ())>, ProviderError> {
            self.0.acquire()
        }
        fn encode(
            &mut self,
            image: (),
            request_key: bool,
            bitrate_kbps: u32,
        ) -> Result<Output<AccessUnit>, ProviderError> {
            self.0.encode(image, request_key, bitrate_kbps)
        }
        fn poll(&mut self) -> Result<Output<AccessUnit>, ProviderError> {
            self.0.poll()
        }
    }
    let publisher = member.clone();
    let open = |live: &mut Live<D>,
                app: butterpollo_session::workstation::supervisor::Application| {
        let Some(source) = engine.resources.services.test_window(app.id) else {
            return Err(Error::Unavailable);
        };
        let format = source.stream_format().map_err(|_| Error::Unavailable)?;
        let surface = Surface::open(live, &publisher, publisher.presentation)
            .map_err(|_| Error::Unavailable)?;
        let mut feed = Feed::paced(surface, BoxedWindow(source), format);
        let approved = engine.resources.services.clone();
        let owner = publisher.clone();
        feed.bind_provisioned_window(app.id, move || approved.can_stream(&owner, app.id))
            .map_err(|_| Error::Denied)?;
        Ok(feed)
    };
    let _ = serve::<D, BoxedWindow>(engine, h, member, socket, open, mpsc::sync_channel(0).1);
}
type Error = work_bind::Error;
type StagedVideo = (Attachment, (u64, u64), Vec<Vec<u8>>);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ClipboardEvent {
    Bound,
    Received,
    Stopped,
}

/// Tracks per-link clipboard polling and queued interleaved copy state so a
/// clipboard stop + rebind within one control burst never flushes a discarded
/// copy on the replacement link.
struct ClipboardLoopState<L = clipboard::Link> {
    copy_pending: Option<L>,
    last_clip_poll: Option<(L, Instant)>,
    cached_destination: Option<clipboard::Revision>,
}

impl<L> Default for ClipboardLoopState<L> {
    fn default() -> Self {
        Self {
            copy_pending: None,
            last_clip_poll: None,
            cached_destination: None,
        }
    }
}

impl<L: Copy + PartialEq> ClipboardLoopState<L> {
    fn on_event(
        &mut self,
        event: Option<ClipboardEvent>,
        current_link: Option<L>,
        refreshed_destination: &mut bool,
    ) {
        if let Some(kind) = event {
            self.cached_destination = None;
            *refreshed_destination = false;
            self.last_clip_poll = None;
            if matches!(kind, ClipboardEvent::Stopped | ClipboardEvent::Bound) {
                self.copy_pending = None;
            }
        }
        self.sync_link(current_link);
    }

    fn sync_link(&mut self, current_link: Option<L>) {
        if self.copy_pending.is_some() && self.copy_pending != current_link {
            self.copy_pending = None;
        }
        if current_link.is_none() {
            self.last_clip_poll = None;
            self.cached_destination = None;
        }
    }

    fn has_pending_copy(&self) -> bool {
        self.copy_pending.is_some()
    }

    fn pending_for(&self, link: L) -> bool {
        self.copy_pending == Some(link)
    }
}

fn stage_video_packets_unlocked<D: ChildDesktop, S: WindowSource<Encoded = AccessUnit>>(
    feed: &mut Feed<S>,
    live: &std::sync::Mutex<Live<D>>,
    sender: &mut video::Sender,
    ts: u32,
) -> Result<Option<StagedVideo>, video::Error> {
    let mut staged = None;
    let ready = feed.deliver_video_unlocked(live, sender, ts, |owner, track, packets| {
        staged = Some((owner.clone(), track, packets.to_vec()));
        true
    })?;
    Ok(ready.then_some(staged).flatten())
}

#[allow(clippy::too_many_arguments)]
fn deliver_staged_video(
    services: &dyn super::worker::Services,
    still_authorized: impl Fn() -> bool,
    expected: &Attachment,
    owner: &Attachment,
    track: (u64, u64),
    packets: &[Vec<u8>],
    deadline: Instant,
    mut send_until: impl FnMut(&[u8], Instant) -> Result<(), Error>,
) -> Result<(), Error> {
    if owner != expected {
        return Err(Error::Denied);
    }
    let mut send_failed = false;
    let emitted = services.emit(owner, track, packets, &mut |record| {
        if !still_authorized() || Instant::now() >= deadline {
            send_failed = true;
            return false;
        }
        if send_until(record, deadline).is_ok() {
            true
        } else {
            send_failed = true;
            false
        }
    });
    if send_failed || !emitted {
        return Err(Error::Unavailable);
    }
    Ok(())
}

fn check_transfer<D: ChildDesktop>(
    live: &mut Live<D>,
    m: &Attachment,
    policy: Option<u64>,
) -> Result<(), Error> {
    live.recheck_isolation().map_err(|_| Error::Denied)?;
    if live.share_policy().map(|p| p.0) != policy
        || !live
            .workstation()
            .is_some_and(|w| w.validate_attachment(m).is_ok())
    {
        return Err(Error::Stale);
    }
    Ok(())
}

fn serve<D: ChildDesktop, S: WindowSource<Encoded = AccessUnit>>(
    engine: &Engine<D>,
    h: &Shared,
    m: Attachment,
    socket: ServerTransport,
    open: impl Fn(
        &mut Live<D>,
        butterpollo_session::workstation::supervisor::Application,
    ) -> Result<Feed<S>, Error>,
    incoming: mpsc::Receiver<Viewer>,
) -> Result<(), Error> {
    let mut feeds: Vec<Feed<S>> = vec![];
    let mut ids = Vec::new();
    let mut audience = Vec::new();
    let mut connection = webauthn::Connection {
        keys: webauthn::Keys::new(h, &m),
        member: None,
    };
    let webauthn::Connection { keys, member } = &mut connection;
    let mut viewer = None;
    if m.role == Role::Control {
        let mut controller = engine
            .live
            .lock()
            .map_err(|_| Error::Unavailable)?
            .open_channels(&m, socket)?;
        controller.delegate_webauthn();
        *member = Some(controller);
    } else {
        viewer = Some(socket);
    }
    let start = Instant::now();
    let mut senders = Vec::<video::Sender>::new();
    let mut browser = None;
    let mut transfer = None;
    let mut clip_state: ClipboardLoopState = ClipboardLoopState::default();
    let mut first = true;
    let mut check = Instant::now();
    let mut next_feed = 0usize;
    while !h.stop.load(Ordering::Acquire)
        && !h.restart.load(Ordering::Acquire)
        && !h.work_access.disconnect_pending()
    {
        if first && start.elapsed() > FIRST_MESSAGE_TIMEOUT {
            return Err(Error::Stale);
        }
        // Drain ready incoming TLS records before advancing video feeds so
        // RWIP input and RWCL clipboard are never starved behind capture/encode.
        let mut drained = false;
        let mut refreshed_destination = false;
        for _ in 0..MAX_CONTROL_BURST {
            if h.stop.load(Ordering::Acquire)
                || h.restart.load(Ordering::Acquire)
                || h.work_access.disconnect_pending()
            {
                break;
            }
            let mut live = engine.live.lock().map_err(|_| Error::Unavailable)?;
            if !live
                .workstation()
                .is_some_and(|s| s.validate_attachment(&m).is_ok())
            {
                if let Some(member) = member.as_mut() {
                    keys.stop(member.transport(), CancelReason::Disconnected)?;
                }
                return Err(Error::Denied);
            }
            let (socket, clip, event) = if let Some(member) = member.as_mut() {
                keys.poll(&mut live, &m, member.transport())?;
                let clip = member.clipboard_link();
                let destination = match clip {
                    None => {
                        clip_state.sync_link(None);
                        None
                    }
                    Some(link) => {
                        clip_state.sync_link(Some(link));
                        if !refreshed_destination
                            || clip_state.cached_destination.is_none()
                            || clip_state
                                .last_clip_poll
                                .is_none_or(|(prev, _)| prev != link)
                            || member.transport().receive_deadline().is_some()
                        {
                            clip_state.cached_destination = live
                                .owned_session()
                                .and_then(|s| engine.resources.services.revision(s).ok());
                            refreshed_destination = true;
                        }
                        clip_state.cached_destination
                    }
                };
                let mut targets = senders.iter_mut().zip(&mut feeds).collect::<Vec<_>>();
                let event =
                    match live.serve_channels_windows(member, &mut targets, destination, false) {
                        Ok(event) => event,
                        Err(error) => {
                            let _ = keys.stop(member.transport(), CancelReason::IsolationLost);
                            return Err(error);
                        }
                    };
                if matches!(
                    &event,
                    Some(Event::Stopped(route)) if route.service() == Service::WebAuthn
                ) {
                    keys.peer_stopped();
                }
                let clip = member.clipboard_link();
                let clip_event = match event.as_ref() {
                    Some(Event::Bound(route)) if route.service() == Service::Clipboard => {
                        Some(ClipboardEvent::Bound)
                    }
                    Some(Event::Received(route)) if route.service() == Service::Clipboard => {
                        Some(ClipboardEvent::Received)
                    }
                    Some(Event::Stopped(route)) if route.service() == Service::Clipboard => {
                        Some(ClipboardEvent::Stopped)
                    }
                    _ => None,
                };
                clip_state.on_event(clip_event, clip, &mut refreshed_destination);
                (member.transport(), clip, event)
            } else {
                let socket = viewer.as_mut().ok_or(Error::Stale)?;
                if check.elapsed() >= Duration::from_millis(500) {
                    live.recheck_isolation().map_err(|_| Error::Denied)?;
                    check = Instant::now();
                }
                let event = socket.receive_if_ready()?.map(Event::Other);
                (socket, None, event)
            };
            let Some(event) = event else {
                break;
            };
            drained = true;
            first = false;
            engine.activity(&m);
            let mut stop_burst = false;
            if let Event::Other(bytes) = event {
                match (bytes.get(..4), bytes.get(5)) {
                    (Some(b"RWBN"), Some(10)) if m.role == Role::Control => {
                        keys.bind(engine, &mut live, &m, socket)?;
                        stop_burst = true;
                    }
                    (Some(b"RWWA"), _) if m.role == Role::Control => {
                        keys.receive(&mut live, &m, socket, &bytes)?;
                        stop_burst = true;
                    }
                    (Some(b"RWBN"), Some(5 | 6)) => {
                        // A layout revision may follow a launch, close or transfer.
                        // Preserve exact existing leases and acquire only new ones.
                        // Never reassign the previous window's live input channel.
                        if socket.route(Service::Input).is_some() {
                            return Err(Error::Conflict);
                        }
                        let (_, apps) = engine.windows(&m).ok_or(Error::Denied)?;
                        let next = apps.iter().map(|app| app.id).collect::<Vec<_>>();
                        if next != ids {
                            let mut retained = std::mem::take(&mut ids)
                                .into_iter()
                                .zip(std::mem::take(&mut feeds))
                                .collect::<std::collections::BTreeMap<_, _>>();
                            for app in apps {
                                feeds.push(match retained.remove(&app.id) {
                                    Some(feed) => feed,
                                    None => open(&mut live, app)?,
                                });
                            }
                            if !retained.is_empty() || !senders.is_empty() {
                                // A viewer must explicitly subscribe to the new layout.
                                audience.clear();
                                browser = None;
                            }
                            ids = next;
                            if let Some(p) = engine
                                .publisher
                                .lock()
                                .map_err(|_| Error::Unavailable)?
                                .as_mut()
                                && p.owner == m
                            {
                                p.apps.clone_from(&ids);
                            }
                        }
                        drop(live);
                        let mut tracks = feeds.iter_mut().collect::<Vec<_>>();
                        senders = socket
                            .respond(|tls, r, send| {
                                video::subscribe_tls_unlocked(
                                    &*engine.live,
                                    &m,
                                    tls,
                                    r,
                                    &mut tracks,
                                    send,
                                )
                            })
                            .map_err(|_| Error::Denied)?;
                        next_feed = 0;
                        break;
                    }
                    (Some(b"RWBN"), Some(7 | 8 | 11)) if m.role == Role::Control => {
                        if transfer.is_some() {
                            return Err(Error::Conflict);
                        }
                        let download = bytes.get(6) == Some(&1);
                        let offer = clip.filter(|_| bytes[5] == 7).and_then(|link| {
                            let pending = if download {
                                live.pending_download(&m, link)
                            } else {
                                live.pending_upload(&m, link)
                            };
                            pending.map(|(offer, index)| service::Offer { link, offer, index })
                        });
                        let selected = engine
                            .resources
                            .services
                            .file(&m, offer, bytes[5], download);
                        let link = socket
                            .respond(|tls, r, send| match selected {
                                Some(FileRequest::Begin(begin)) if Some(begin.0.link) == clip => {
                                    let (offer, target) = *begin;
                                    live.begin_file_tls(&m, offer, target, tls, r, |reply| {
                                        send(reply)
                                    })
                                }
                                Some(FileRequest::Direct(selection)) => {
                                    let (file, destination, direction, target) = *selection;
                                    let approval = live.approve_share_transfer(
                                        file.share,
                                        destination,
                                        direction,
                                    )?;
                                    live.begin_direct_file_tls(
                                        &m,
                                        file,
                                        approval,
                                        target,
                                        tls,
                                        r,
                                        |reply| send(reply),
                                    )
                                }
                                Some(FileRequest::Resume(prior)) => {
                                    live.resume_file_tls(&m, prior, tls, r, |reply| send(reply))
                                }
                                _ => {
                                    tls.receive(&m.workspace_token(), m.generation, r)?;
                                    Err(service::Error::Denied)
                                }
                            })
                            .map_err(|_| Error::Denied)?;
                        engine.resources.services.file_bound(&m, link);
                        transfer = Some((link, download));
                        if download {
                            send_chunk(&mut live, &m, socket, link)?
                        }
                        stop_burst = true;
                    }
                    (Some(b"RWFT"), _) if m.role == Role::Control => {
                        let (link, download) = transfer.ok_or(Error::Denied)?;
                        match live
                            .receive_file(&m, link, &bytes)
                            .map_err(|_| Error::Denied)?
                        {
                            service::Reply::Acknowledged if download => {
                                send_chunk(&mut live, &m, socket, link)?
                            }
                            service::Reply::Ack(ack) => socket.send(&ack)?,
                            service::Reply::Committed { confirmation, file } => {
                                if let Some(file) = file {
                                    let policy = live.share_policy().map(|p| p.0);
                                    drop(live);
                                    let complete = engine
                                        .resources
                                        .services
                                        .stage_upload(&m, link, file)
                                        .map_err(|_| Error::Unavailable)?;
                                    live = engine.live.lock().map_err(|_| Error::Unavailable)?;
                                    check_transfer(&mut live, &m, policy)?;
                                    complete().map_err(|_| Error::Unavailable)?;
                                } else if download {
                                    engine
                                        .resources
                                        .services
                                        .downloaded(&m, link)
                                        .map_err(|_| Error::Unavailable)?;
                                } else {
                                    return Err(Error::Denied);
                                }
                                transfer = None;
                                socket.send(&confirmation)?;
                                stop_burst = true;
                            }
                            _ => return Err(Error::Invalid),
                        }
                    }
                    _ => return Err(Error::Denied),
                }
            }
            drop(live);
            if stop_burst {
                break;
            }
        }
        if h.stop.load(Ordering::Acquire)
            || h.restart.load(Ordering::Acquire)
            || h.work_access.disconnect_pending()
        {
            break;
        }
        // Pump playback, throttled clipboard change checks, and viewer joins
        // while releasing the live lock before per-feed video advance.
        {
            let mut live = engine.live.lock().map_err(|_| Error::Unavailable)?;
            if !live
                .workstation()
                .is_some_and(|s| s.validate_attachment(&m).is_ok())
            {
                if let Some(member) = member.as_mut() {
                    keys.stop(member.transport(), CancelReason::Disconnected)?;
                }
                return Err(Error::Denied);
            }
            if let Some(member) = member.as_mut() {
                if let Some(route) = member.transport().route(Service::Playback).cloned() {
                    live.send_playback(member, &route)?;
                }
                let clip = member.clipboard_link();
                clip_state.sync_link(clip);
                if let Some(link) = clip
                    && let Some(route) = member.transport().route(Service::Clipboard).cloned()
                {
                    let poll_due = clip_state.last_clip_poll.is_none_or(|(prev, at)| {
                        prev != link || at.elapsed() >= CLIPBOARD_POLL_INTERVAL
                    });
                    if !clip_state.has_pending_copy() && poll_due {
                        clip_state.last_clip_poll = Some((link, Instant::now()));
                        if let Some((revision, format)) =
                            engine.resources.services.clipboard_change(&m, link)
                        {
                            clip_state.cached_destination = Some(revision);
                            let available = if format == clipboard::Format::Files {
                                let policy = live.share_policy().map(|p| p.0);
                                drop(live);
                                let prepared =
                                    engine.resources.services.stage_clipboard(&m, revision);
                                live = engine.live.lock().map_err(|_| Error::Unavailable)?;
                                check_transfer(&mut live, &m, policy)?;
                                prepared.and_then(|complete| complete()).is_ok()
                            } else {
                                true
                            };
                            if available && member.clipboard_link() == Some(link) {
                                if route.interleaved() {
                                    live.queue_clipboard(member, &route, revision, format)?;
                                    clip_state.copy_pending = Some(link);
                                } else {
                                    live.send_clipboard(member, &route, revision, format)?;
                                }
                            }
                        }
                    }
                    if clip_state.pending_for(link) && live.flush_clipboard(member, &route)? {
                        clip_state.copy_pending = None;
                    }
                } else {
                    clip_state.sync_link(None);
                }
            }
        }
        audience.extend(incoming.try_iter().map(|viewer| (viewer, Vec::new())));
        audience.retain_mut(|(viewer, outputs)| {
            viewer.poll(&*engine.live, &mut feeds, outputs).is_ok()
        });
        let mut video_work = false;
        let count = feeds.len().min(senders.len());
        for _ in 0..count {
            if h.stop.load(Ordering::Acquire)
                || h.restart.load(Ordering::Acquire)
                || h.work_access.disconnect_pending()
                || feeds.is_empty()
                || senders.is_empty()
            {
                break;
            }
            let len = feeds.len().min(senders.len());
            let i = next_feed % len;
            let services = &engine.resources.services;
            let mut feed_failed = false;

            if i == 0 && m.role == Role::Control {
                if !services.browser_pending(&m) {
                    browser = None;
                } else if browser.is_none() {
                    let mut live = engine.live.lock().map_err(|_| Error::Unavailable)?;
                    if !live
                        .workstation()
                        .is_some_and(|s| s.validate_attachment(&m).is_ok())
                    {
                        if let Some(member) = member.as_mut() {
                            keys.stop(member.transport(), CancelReason::Disconnected)?;
                        }
                        return Err(Error::Denied);
                    }
                    match feeds[i].subscribe(&mut *live, &m) {
                        Ok(sub) => browser = Some(sub),
                        Err(_) => feed_failed = true,
                    }
                }
            }

            let advanced = if feed_failed {
                Err(())
            } else {
                // Release `engine.live` across blocking capture/encode work on
                // the window source and strictly revalidate on every lock reentry.
                feeds[i]
                    .advance_unlocked(&*engine.live, u32::MAX)
                    .map_err(|_| ())
            };

            match advanced {
                Ok(false) => {
                    next_feed = (i + 1) % len;
                    continue;
                }
                Ok(true) => {
                    if i == 0 && browser.is_some() {
                        {
                            let live = engine.live.lock().map_err(|_| Error::Unavailable)?;
                            if !live
                                .workstation()
                                .is_some_and(|s| s.validate_attachment(&m).is_ok())
                            {
                                if let Some(member) = member.as_mut() {
                                    keys.stop(member.transport(), CancelReason::Disconnected)?;
                                }
                                return Err(Error::Denied);
                            }
                        }
                        if let Some(receiver) = browser.as_mut() {
                            let mut key = false;
                            if feeds[i]
                                .deliver_unlocked(&*engine.live, receiver, |owner, _, unit| {
                                    key = services.browser_video(owner, ids[i], unit);
                                    true
                                })
                                .is_err()
                            {
                                feed_failed = true;
                            } else if key {
                                feeds[i].request_keyframe();
                            }
                        }
                    }

                    if !feed_failed {
                        let ts = (start.elapsed().as_micros() * 90 / 1000) as u32;

                        // Stage each viewer's encrypted packets without holding
                        // `engine.live` across packetization or blocking worker
                        // recheck, then revalidate exact viewer attachment
                        // authority before every packet written to the socket.
                        let mut idx = 0;
                        while idx < audience.len() {
                            let has_track = audience[idx].1.get(i).is_some();
                            if !has_track {
                                if audience[idx].1.is_empty() {
                                    idx += 1;
                                } else {
                                    audience.remove(idx);
                                }
                                continue;
                            }
                            {
                                let live = engine.live.lock().map_err(|_| Error::Unavailable)?;
                                if !live
                                    .workstation()
                                    .is_some_and(|s| s.validate_attachment(&m).is_ok())
                                {
                                    if let Some(member) = member.as_mut() {
                                        keys.stop(member.transport(), CancelReason::Disconnected)?;
                                    }
                                    return Err(Error::Denied);
                                }
                            }
                            let staged = {
                                let (_, outputs) = &mut audience[idx];
                                stage_video_packets_unlocked(
                                    &mut feeds[i],
                                    &*engine.live,
                                    &mut outputs[i],
                                    ts,
                                )
                            };
                            match staged {
                                Ok(Some((owner, track, packets))) => {
                                    let (viewer, _) = &mut audience[idx];
                                    let deadline = Instant::now() + VIDEO_PICTURE_SEND_BUDGET;
                                    let viewer_member = &viewer.member;
                                    let still_authorized = || {
                                        if h.stop.load(Ordering::Acquire)
                                            || h.restart.load(Ordering::Acquire)
                                            || h.work_access.disconnect_pending()
                                        {
                                            return false;
                                        }
                                        engine.live.lock().is_ok_and(|live| {
                                            live.workstation()
                                                .is_some_and(|s| s.validate_attachment(&m).is_ok())
                                                && live.allows_video_packet(viewer_member, track)
                                        })
                                    };
                                    if deliver_staged_video(
                                        services.as_ref(),
                                        still_authorized,
                                        viewer_member,
                                        &owner,
                                        track,
                                        &packets,
                                        deadline,
                                        |record, limit| viewer.socket.send_until(record, limit),
                                    )
                                    .is_ok()
                                    {
                                        idx += 1;
                                    } else {
                                        audience.remove(idx);
                                    }
                                }
                                Ok(None) => {
                                    idx += 1;
                                }
                                Err(_) => {
                                    let live =
                                        engine.live.lock().map_err(|_| Error::Unavailable)?;
                                    if !live
                                        .workstation()
                                        .is_some_and(|s| s.validate_attachment(&m).is_ok())
                                    {
                                        if let Some(member) = member.as_mut() {
                                            keys.stop(
                                                member.transport(),
                                                CancelReason::Disconnected,
                                            )?;
                                        }
                                        return Err(Error::Denied);
                                    }
                                    audience.remove(idx);
                                }
                            }
                        }

                        // Stage controller/main viewer packets without holding
                        // `engine.live` across packetization or blocking worker
                        // recheck, then revalidate exact attachment authority
                        // before every packet written to the socket.
                        {
                            let live = engine.live.lock().map_err(|_| Error::Unavailable)?;
                            if !live
                                .workstation()
                                .is_some_and(|s| s.validate_attachment(&m).is_ok())
                            {
                                if let Some(member) = member.as_mut() {
                                    keys.stop(member.transport(), CancelReason::Disconnected)?;
                                }
                                return Err(Error::Denied);
                            }
                        }
                        let main_staged = stage_video_packets_unlocked(
                            &mut feeds[i],
                            &*engine.live,
                            &mut senders[i],
                            ts,
                        );
                        match main_staged {
                            Ok(Some((owner, track, packets))) => {
                                let socket = if let Some(member) = member.as_mut() {
                                    member.transport()
                                } else {
                                    viewer.as_mut().ok_or(Error::Stale)?
                                };
                                let deadline = Instant::now() + VIDEO_PICTURE_SEND_BUDGET;
                                let still_authorized = || {
                                    if h.stop.load(Ordering::Acquire)
                                        || h.restart.load(Ordering::Acquire)
                                        || h.work_access.disconnect_pending()
                                    {
                                        return false;
                                    }
                                    engine
                                        .live
                                        .lock()
                                        .is_ok_and(|live| live.allows_video_packet(&m, track))
                                };
                                if let Err(error) = deliver_staged_video(
                                    services.as_ref(),
                                    still_authorized,
                                    &m,
                                    &owner,
                                    track,
                                    &packets,
                                    deadline,
                                    |record, limit| socket.send_until(record, limit),
                                ) {
                                    if let Some(member) = member.as_mut() {
                                        let _ = keys
                                            .stop(member.transport(), CancelReason::Disconnected);
                                    }
                                    return Err(error);
                                }
                                video_work = true;
                                next_feed = (i + 1) % len;
                                // Yield after delivering one picture so queued RWIP/RWCL
                                // records and concurrent HTTP requests run immediately.
                                break;
                            }
                            Ok(None) => {
                                video_work = true;
                                next_feed = (i + 1) % len;
                                break;
                            }
                            Err(_) => {
                                let live = engine.live.lock().map_err(|_| Error::Unavailable)?;
                                if !live
                                    .workstation()
                                    .is_some_and(|s| s.validate_attachment(&m).is_ok())
                                {
                                    if let Some(member) = member.as_mut() {
                                        keys.stop(member.transport(), CancelReason::Disconnected)?;
                                    }
                                    return Err(Error::Denied);
                                }
                                feed_failed = true;
                            }
                        }
                    }
                }
                Err(()) => {
                    feed_failed = true;
                }
            }

            if feed_failed {
                // Only terminate mTLS on verified loss of session isolation or
                // attachment; a single-window capture error retires only that
                // track while keeping RWIP/RWCL and healthy sibling tracks up.
                let mut live = engine.live.lock().map_err(|_| Error::Unavailable)?;
                let session_healthy = live.phase() == CoordinatorPhase::Active
                    && live.recheck_isolation().is_ok()
                    && live
                        .workstation()
                        .is_some_and(|s| s.validate_attachment(&m).is_ok());
                if !session_healthy {
                    if let Some(member) = member.as_mut() {
                        let _ = keys.stop(member.transport(), CancelReason::IsolationLost);
                    }
                    return Err(Error::Unavailable);
                }
                feeds.remove(i).retire();
                senders.remove(i);
                ids.remove(i);
                if i == 0 {
                    browser = None;
                }
                for (_, outputs) in &mut audience {
                    if i < outputs.len() {
                        outputs.remove(i);
                    }
                }
                if let Some(p) = engine
                    .publisher
                    .lock()
                    .map_err(|_| Error::Unavailable)?
                    .as_mut()
                    && p.owner == m
                {
                    p.apps.clone_from(&ids);
                }
                next_feed = if feeds.is_empty() { 0 } else { i % feeds.len() };
                video_work = true;
                break;
            }
        }
        if !drained && !video_work && !clip_state.has_pending_copy() {
            std::thread::sleep(Duration::from_millis(3));
        }
    }
    if let Some(member) = member.as_mut() {
        keys.stop(member.transport(), CancelReason::Disconnected)?;
    }
    Ok(())
}
fn send_chunk<D: ChildDesktop>(
    live: &mut Live<D>,
    m: &Attachment,
    socket: &mut ServerTransport,
    link: service::Link,
) -> Result<(), Error> {
    match live.download_file_chunk(m, link) {
        Ok(bytes) => socket.send(&bytes),
        Err(service::Error::Conflict) => Ok(()), // Waiting for the peer's Finish.
        Err(_) => Err(Error::Unavailable),
    }
}

/// Test-only client uses an independently pinned root and sends a real
/// binding. A refusal must authenticate under the expected ticket exporter.
#[cfg(feature = "test-support")]
pub fn loopback_test(
    h: &Shared,
    ticket: &rubylight_native_api::workstation::AttachmentTicket,
) -> anyhow::Result<()> {
    let stranger = butterpollo_crypto::crypto::Identity::generate()?;
    anyhow::ensure!(try_binding(h, ticket, &stranger, work_bind::ALPN).is_err());
    anyhow::ensure!(try_binding(h, ticket, &h.identity, b"http/1.1").is_err());
    try_binding(h, ticket, &h.identity, work_bind::ALPN)
}

#[cfg(feature = "test-support")]
fn try_binding(
    h: &Shared,
    ticket: &rubylight_native_api::workstation::AttachmentTicket,
    client: &butterpollo_crypto::crypto::Identity,
    alpn: &[u8],
) -> anyhow::Result<()> {
    use rubylight_wire::{work_audio, work_bind::transport::ClientTransport};
    use rustls::{
        ClientConfig, ClientConnection,
        pki_types::{CertificateDer, ServerName},
    };
    let der = CertificateDer::from(h.identity.der.clone());
    let mut roots = rustls::RootCertStore::empty();
    roots.add(der.clone())?;
    let key = rustls_pemfile::private_key(&mut client.private_pem.as_bytes())?.unwrap();
    let mut cfg =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])?
            .with_root_certificates(roots)
            .with_client_auth_cert(vec![CertificateDer::from(client.der.clone())], key)?;
    cfg.resumption = rustls::client::Resumption::disabled();
    cfg.alpn_protocols = vec![alpn.to_vec()];
    let mut tls = ClientConnection::new(Arc::new(cfg), ServerName::try_from("localhost")?)?;
    let mut tcp = TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, ticket.work_port))?;
    tcp.set_read_timeout(Some(Duration::from_secs(5)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(5)))?;
    while tls.is_handshaking() {
        tls.complete_io(&mut tcp)?;
    }
    anyhow::ensure!(
        tls.alpn_protocol() == Some(work_bind::ALPN)
            && tls.protocol_version() == Some(rustls::ProtocolVersion::TLSv1_3)
    );
    let mut client = ClientTransport::new(
        StreamOwned::new(tls, tcp),
        &h.identity.der,
        &ticket.attachment_token,
        ticket.generation,
        Duration::from_secs(5),
    )
    .unwrap();
    let (pending, body) = client
        .binding()
        .unwrap()
        .begin(work_bind::Request::Audio(work_audio::Request {
            challenge: [9; 16],
            direction: work_audio::Direction::Microphone,
        }))
        .unwrap();
    client
        .send(&body)
        .map_err(|_| anyhow::anyhow!("Work binding send failed"))?;
    let reply = client
        .receive()
        .map_err(|_| anyhow::anyhow!("Work binding reply failed"))?;
    anyhow::ensure!(matches!(
        client.binding().unwrap().finish(pending, &reply),
        Err(Error::Denied)
    ));
    client.close();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workstation::{
        recovery::{Mutation, Outcome, Recovery},
        worker::{self, Action, Inventory, Services},
    };
    use butterpollo_session::workstation::{
        AccessPath, ClipboardBoundary, DeviceBoundary, Effects, InputBoundary, IsolationEvidence,
        LockPolicy, MediaBoundary, Permissions, PresentationId, SessionEvidence, SessionIdentity,
        Workstation,
        provider::{ProviderFrame, ProviderSession},
    };
    use std::sync::atomic::AtomicBool;

    struct EmitStub;

    impl Recovery for EmitStub {
        fn restore_if_owned(&self, _: &Mutation) -> anyhow::Result<Outcome> {
            Ok(Outcome::AlreadyReleased)
        }
    }

    impl Services for EmitStub {
        fn interrupt(&self) {}
        fn approved(&self) -> Option<butterpollo_session::workstation::catalog::Approved> {
            Some(Default::default())
        }
        fn observe(&self, _: &ProviderSession) -> worker::Result<IsolationEvidence> {
            unreachable!()
        }
        fn first_frame(
            &self,
            _: &ProviderSession,
            _: PresentationId,
        ) -> worker::Result<ProviderFrame> {
            unreachable!()
        }
        fn effects(&self, _: u64, _: Effects) -> worker::Result<()> {
            Ok(())
        }
        fn shutdown(&self, _: u64) -> worker::Result<()> {
            Ok(())
        }
        fn inventory(&self, _: &ProviderSession) -> worker::Result<Inventory> {
            Ok(Inventory::default())
        }
        fn plan(&self, _: u64, _: &Action) -> worker::Result<Vec<Mutation>> {
            Ok(vec![])
        }
        fn execute(
            &self,
            _: &ProviderSession,
            _: &Action,
            _: &dyn Fn() -> bool,
        ) -> worker::Result<()> {
            Ok(())
        }
        fn emit(
            &self,
            m: &Attachment,
            track: (u64, u64),
            packets: &[Vec<u8>],
            send: &mut dyn FnMut(&[u8]) -> bool,
        ) -> bool {
            if packets.is_empty() {
                return false;
            }
            for packet in packets {
                let Ok(record) = work_bind::video_record(m.generation, track, packet) else {
                    return false;
                };
                if !send(&record) {
                    return false;
                }
            }
            true
        }
    }

    fn test_attachment() -> Attachment {
        let pres = PresentationId::new();
        let mut ws = Workstation::start(
            IsolationEvidence {
                sample: 1,
                session: SessionEvidence {
                    target: SessionIdentity {
                        provider: "test".into(),
                        session_id: 2,
                        account: "test".into(),
                        logon_id: 3,
                        desktop: "default".into(),
                        worker_pid: 4,
                        worker_created: 5,
                    },
                    console_session_id: 1,
                    console_account: "test".into(),
                    target_active: true,
                    console_active: true,
                },
                media: MediaBoundary {
                    display_lease: 1,
                    audio_lease: 2,
                    display_bound: true,
                    audio_bound: true,
                },
                input: InputBoundary {
                    desktop_lease: 3,
                    targets_worker: true,
                    console_isolated: true,
                    supported: true,
                },
                clipboard: ClipboardBoundary {
                    clipboard_lease: 4,
                    isolated: true,
                },
                device: DeviceBoundary {
                    device_lease: 5,
                    isolated: true,
                },
            }
            .verify()
            .unwrap(),
            LockPolicy::DisconnectOnLock,
        );
        ws.grant(
            "dev-listener",
            Permissions {
                viewer: Some(pres),
                control: true,
                ..Default::default()
            },
        );
        ws.admit("dev-listener", Role::Control, AccessPath::Lan, pres)
            .unwrap()
    }

    #[test]
    fn clipboard_stop_and_rebind_in_one_burst_clears_copy_pending() {
        let mut state: ClipboardLoopState<u64> = ClipboardLoopState::default();
        let mut refreshed = true;
        state.copy_pending = Some(1);
        state.cached_destination = clipboard::Revision::new(5);
        state.last_clip_poll = Some((1, Instant::now()));

        // Control burst step 1: peer stops Clipboard link 1 -> pending copy is cleared.
        state.on_event(Some(ClipboardEvent::Stopped), None, &mut refreshed);
        assert!(!state.has_pending_copy());
        assert!(!refreshed);
        assert!(state.cached_destination.is_none());
        assert!(state.last_clip_poll.is_none());

        // Control burst step 2: peer immediately rebinds Clipboard link 2 in the same burst.
        state.on_event(Some(ClipboardEvent::Bound), Some(2), &mut refreshed);
        assert!(!state.has_pending_copy());
        assert!(!state.pending_for(2));

        // Even if copy_pending was still pointing at link 1 when link changed directly to link 2,
        // sync_link / Bound clears it so flush_clipboard is never invoked for link 2.
        state.copy_pending = Some(1);
        state.on_event(Some(ClipboardEvent::Bound), Some(2), &mut refreshed);
        assert!(!state.has_pending_copy());
        assert!(!state.pending_for(2));

        state.copy_pending = Some(1);
        state.sync_link(Some(2));
        assert!(!state.has_pending_copy());
        assert!(!state.pending_for(2));

        // Non-clipboard event on the same link preserves pending copy.
        state.copy_pending = Some(2);
        state.on_event(None, Some(2), &mut refreshed);
        assert!(state.pending_for(2));
    }

    #[test]
    fn deliver_staged_video_propagates_transport_write_failure_as_unavailable() {
        let owner = test_attachment();
        let packets = vec![vec![1u8; 64], vec![2u8; 64], vec![3u8; 64]];
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut attempts = 0usize;

        let result = deliver_staged_video(
            &EmitStub,
            || true,
            &owner,
            &owner,
            (10, 20),
            &packets,
            deadline,
            |_record, limit| {
                assert_eq!(limit, deadline);
                attempts += 1;
                if attempts == 2 {
                    Err(Error::Unavailable)
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(result, Err(Error::Unavailable));
        assert_eq!(
            attempts, 2,
            "write failure must abort immediately without attempting later packets"
        );
    }

    #[test]
    fn deliver_staged_video_aborts_when_cumulative_budget_expires_or_host_stops() {
        let owner = test_attachment();
        let packets = vec![vec![1u8; 64], vec![2u8; 64], vec![3u8; 64]];

        // 1. Expired cumulative deadline fails closed without sending any record.
        let expired = Instant::now()
            .checked_sub(Duration::from_millis(1))
            .unwrap_or_else(Instant::now);
        let mut sent = 0usize;
        let result = deliver_staged_video(
            &EmitStub,
            || true,
            &owner,
            &owner,
            (10, 20),
            &packets,
            expired,
            |_, _| {
                sent += 1;
                Ok(())
            },
        );
        assert_eq!(result, Err(Error::Unavailable));
        assert_eq!(sent, 0);

        // 2. Host stop/disconnect mid-picture aborts remaining packets cleanly.
        let running = AtomicBool::new(true);
        let mut sent = 0usize;
        let result = deliver_staged_video(
            &EmitStub,
            || running.load(Ordering::Acquire),
            &owner,
            &owner,
            (10, 20),
            &packets,
            Instant::now() + Duration::from_secs(2),
            |_, _| {
                sent += 1;
                running.store(false, Ordering::Release);
                Ok(())
            },
        );
        assert_eq!(result, Err(Error::Unavailable));
        assert_eq!(sent, 1);
    }

    #[test]
    fn deliver_staged_video_stops_remaining_packets_when_viewer_is_disconnected_mid_picture() {
        let viewer = test_attachment();
        let packets = vec![vec![1u8; 64], vec![2u8; 64], vec![3u8; 64]];
        let viewer_attached = AtomicBool::new(true);
        let mut sent = 0usize;
        let result = deliver_staged_video(
            &EmitStub,
            || viewer_attached.load(Ordering::Acquire),
            &viewer,
            &viewer,
            (10, 20),
            &packets,
            Instant::now() + Duration::from_secs(2),
            |_, _| {
                sent += 1;
                // Simulate independent viewer disconnection after packet 1.
                viewer_attached.store(false, Ordering::Release);
                Ok(())
            },
        );
        assert_eq!(result, Err(Error::Unavailable));
        assert_eq!(
            sent, 1,
            "remaining packets must never reach an independently disconnected viewer"
        );
    }
}
