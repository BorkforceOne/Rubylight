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

pub(super) type Stream = StreamOwned<ServerConnection, TcpStream>;

pub(super) fn prepare(h: &Shared, socket: TcpListener) -> anyhow::Result<mpsc::Sender<()>> {
    socket.set_nonblocking(true)?;
    let config = crate::tls::work_config(h)?;
    let host = Arc::downgrade(h);
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("work-listener".into())
        .spawn(move || {
            if rx.recv().is_err() {
                return;
            }
            let slots = Arc::new(tokio::sync::Semaphore::new(32));
            let mut next = Instant::now();
            while let Some(h) = host.upgrade() {
                if h.stop.load(Ordering::Acquire) || h.restart.load(Ordering::Acquire) {
                    break;
                }
                if Instant::now() >= next {
                    if let Some(r) = h.work_runtime.get() {
                        r.tick(&h)
                    }
                    next = Instant::now() + Duration::from_millis(250);
                }
                match socket.accept() {
                    Ok((tcp, peer)) => {
                        let Ok(slot) = slots.clone().try_acquire_owned() else {
                            continue;
                        };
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
                                if let Some(r) = h.work_runtime.get() {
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
    Ok(tx)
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
    let coordinator = engine.live.clone();
    let owner = owner.clone();
    std::thread::Builder::new()
        .name("work-browser-video".into())
        .spawn(move || {
            while services.browser_pending(&owner) {
                let Ok(mut live) = coordinator.lock() else {
                    break;
                };
                let mut key = false;
                match feed.advance(&mut *live, u32::MAX) {
                    Ok(true) => {
                        if feed
                            .deliver(&mut *live, &mut receiver, |member, _, unit| {
                                key = services.browser_video(member, unit);
                                true
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Ok(false) => {}
                    Err(_) => break,
                }
                if key {
                    feed.request_keyframe();
                }
                drop(live);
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
        live: &mut Live<D>,
        feeds: &mut [Feed<S>],
        senders: &mut Vec<video::Sender>,
    ) -> Result<(), Error> {
        if !live
            .workstation()
            .is_some_and(|s| s.validate_attachment(&self.member).is_ok())
        {
            return Err(Error::Denied);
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
                video::subscribe_tls(live, &self.member, tls, r, &mut tracks, send)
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
    let mut feeds = Vec::new();
    for app in apps {
        let Ok(mut live) = engine.live.lock() else {
            return;
        };
        let Ok(selection) = live.select_running_window(&publisher, app) else {
            return;
        };
        let Ok(mut feed) = live.open_window(&publisher, selection) else {
            return;
        };
        let approved = engine.resources.services.clone();
        if app.reopen.is_some()
            || feed
                .bind_provisioned_window(app.id, move || {
                    approved
                        .approved()
                        .is_some_and(|apps| apps.contains_key(&app.id))
                })
                .is_err()
        {
            return;
        }
        if let Some(choices) = engine.choices()
            && feed.set_choices(choices).is_err()
        {
            return;
        }
        feeds.push(feed);
    }
    let (joins, incoming) = mpsc::sync_channel(32);
    let joins = Arc::new(joins);
    let Ok(mut slot) = engine.publisher.lock() else {
        return;
    };
    *slot = Some(Publisher {
        owner: publisher,
        apps: ids,
        joins: Arc::downgrade(&joins),
    });
    drop(slot);
    let _ = serve(engine, h, member, socket, feeds, incoming);
    drop(joins);
}

#[cfg(any(test, feature = "test-support"))]
pub(super) fn test_connection<D: ChildDesktop>(
    engine: &Engine<D>,
    h: &Shared,
    member: Attachment,
    socket: ServerTransport,
) {
    use butterpollo_session::workstation::{presentation::feed::Output, provider::ProviderError};
    struct NoWindow;
    impl WindowSource for NoWindow {
        type Image = ();
        type Encoded = AccessUnit;
        fn recheck(&mut self) -> Result<(), ProviderError> {
            Err(ProviderError::Unavailable)
        }
        fn acquire(&mut self) -> Result<Option<(Instant, ())>, ProviderError> {
            Err(ProviderError::Unavailable)
        }
        fn encode(&mut self, _: (), _: bool, _: u32) -> Result<Output<AccessUnit>, ProviderError> {
            Err(ProviderError::Unavailable)
        }
        fn poll(&mut self) -> Result<Output<AccessUnit>, ProviderError> {
            Err(ProviderError::Unavailable)
        }
    }
    let _ = serve::<D, NoWindow>(engine, h, member, socket, vec![], mpsc::sync_channel(0).1);
}
type Error = work_bind::Error;

fn serve<D: ChildDesktop, S: WindowSource<Encoded = AccessUnit>>(
    engine: &Engine<D>,
    h: &Shared,
    m: Attachment,
    socket: ServerTransport,
    mut feeds: Vec<Feed<S>>,
    incoming: mpsc::Receiver<Viewer>,
) -> Result<(), Error> {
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
    let mut copy_pending = false;
    let mut first = true;
    let mut check = Instant::now();
    while !h.stop.load(Ordering::Acquire)
        && !h.restart.load(Ordering::Acquire)
        && !h.work_access.disconnect_pending()
    {
        if first && start.elapsed() > Duration::from_secs(10) {
            return Err(Error::Stale);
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
            let destination = clip.and_then(|_| {
                engine
                    .resources
                    .services
                    .revision(live.owned_session()?)
                    .ok()
            });
            let target = senders.first_mut().zip(feeds.first_mut());
            let event = match live.serve_channels(member, target, destination, false) {
                Ok(event) => event,
                Err(error) => {
                    let _ = keys.stop(member.transport(), CancelReason::IsolationLost);
                    return Err(error);
                }
            };
            if matches!(&event, Some(Event::Stopped(route)) if route.service() == Service::WebAuthn)
            {
                keys.peer_stopped();
            }
            if let Some(route) = member.transport().route(Service::Playback).cloned() {
                live.send_playback(member, &route)?;
            }
            let clip = member.clipboard_link();
            if let Some(link) = clip
                && let Some(route) = member.transport().route(Service::Clipboard).cloned()
            {
                if !copy_pending
                    && let Some((revision, format)) =
                        engine.resources.services.clipboard_change(&m, link)
                {
                    if route.interleaved() {
                        live.queue_clipboard(member, &route, revision, format)?;
                        copy_pending = true;
                    } else {
                        live.send_clipboard(member, &route, revision, format)?;
                    }
                }
                if copy_pending {
                    copy_pending = !live.flush_clipboard(member, &route)?;
                }
            } else {
                copy_pending = false;
            }
            (member.transport(), clip, event)
        } else {
            let socket = viewer.as_mut().ok_or(Error::Stale)?;
            if check.elapsed() >= Duration::from_millis(500) {
                live.recheck_isolation().map_err(|_| Error::Denied)?;
                check = Instant::now();
            }
            (socket, None, None)
        };
        let event = if m.role == Role::Viewer {
            socket.receive_if_ready()?.map(Event::Other)
        } else {
            event
        };
        let idle = event.is_none();
        if let Some(event) = event {
            first = false;
            engine.activity(&m);
            if let Event::Other(bytes) = event {
                match (bytes.get(..4), bytes.get(5)) {
                    (Some(b"RWBN"), Some(10)) if m.role == Role::Control => {
                        keys.bind(engine, &mut live, &m, socket)?
                    }
                    (Some(b"RWWA"), _) if m.role == Role::Control => {
                        keys.receive(&mut live, &m, socket, &bytes)?
                    }
                    (Some(b"RWBN"), Some(5 | 6)) => {
                        let mut tracks = feeds.iter_mut().collect::<Vec<_>>();
                        senders = socket
                            .respond(|tls, r, send| {
                                video::subscribe_tls(&mut *live, &m, tls, r, &mut tracks, send)
                            })
                            .map_err(|_| Error::Denied)?;
                    }
                    (Some(b"RWBN"), Some(7 | 8)) if m.role == Role::Control => {
                        if transfer.is_some() {
                            return Err(Error::Conflict);
                        }
                        let offer = clip.and_then(|link| {
                            live.pending_upload(&m, link)
                                .map(|(offer, index)| service::Offer { link, offer, index })
                        });
                        let selected = engine.resources.services.file(&m, offer, bytes[5] == 8);
                        let link = socket
                            .respond(|tls, r, send| match selected {
                                Some(FileRequest::Begin(offer, target))
                                    if Some(offer.link) == clip =>
                                {
                                    live.begin_file_tls(&m, offer, target, tls, r, |reply| {
                                        send(reply)
                                    })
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
                        let download = bytes.get(6) == Some(&1);
                        engine.resources.services.file_bound(&m, link);
                        transfer = Some((link, download));
                        if download {
                            send_chunk(&mut live, &m, socket, link)?
                        }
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
                                    engine
                                        .resources
                                        .services
                                        .committed(&m, file)
                                        .map_err(|_| Error::Unavailable)?;
                                }
                                transfer = None;
                                socket.send(&confirmation)?;
                            }
                            _ => return Err(Error::Invalid),
                        }
                    }
                    _ => return Err(Error::Denied),
                }
            }
        }
        audience.extend(incoming.try_iter().map(|viewer| (viewer, Vec::new())));
        audience
            .retain_mut(|(viewer, outputs)| viewer.poll(&mut live, &mut feeds, outputs).is_ok());
        for (i, (feed, sender)) in feeds.iter_mut().zip(&mut senders).enumerate() {
            let services = &engine.resources.services;
            if i == 0 && m.role == Role::Control {
                if !services.browser_pending(&m) {
                    browser = None;
                } else if browser.is_none() {
                    browser = Some(
                        feed.subscribe(&mut *live, &m)
                            .map_err(|_| Error::Unavailable)?,
                    );
                }
            }
            if feed
                .advance(&mut *live, u32::MAX)
                .map_err(|_| Error::Unavailable)?
            {
                if i == 0
                    && let Some(receiver) = browser.as_mut()
                {
                    let mut key = false;
                    feed.deliver(&mut *live, receiver, |owner, _, unit| {
                        key = services.browser_video(owner, unit);
                        true
                    })
                    .map_err(|_| Error::Unavailable)?;
                    if key {
                        feed.request_keyframe();
                    }
                }
                let ts = (start.elapsed().as_micros() * 90 / 1000) as u32;
                audience.retain_mut(|(viewer, outputs)| {
                    let Some(output) = outputs.get_mut(i) else {
                        return outputs.is_empty();
                    };
                    feed.deliver_video(&mut *live, output, ts, |owner, track, packets| {
                        services.emit(owner, track, packets, &mut |record| {
                            owner == &viewer.member && viewer.socket.send(record).is_ok()
                        })
                    })
                    .is_ok()
                });
                feed.deliver_video(&mut *live, sender, ts, |owner, track, packets| {
                    engine
                        .resources
                        .services
                        .emit(owner, track, packets, &mut |record| {
                            owner == &m && socket.send(record).is_ok()
                        })
                })
                .map_err(|_| Error::Unavailable)?;
            }
        }
        drop(live);
        if idle {
            std::thread::sleep(Duration::from_millis(3))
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
