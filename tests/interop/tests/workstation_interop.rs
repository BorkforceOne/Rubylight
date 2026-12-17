//! Nightjar's paired native requests and private Work connection against the
//! host runtime. Only the child desktop, its services and window pixels are synthetic.
mod common;

use anyhow::Result;
use api::{AttachmentTicket, SessionAction, SessionReply, WorkPhase};
use butterpollo_session::{native::VIEW, workstation as host};
use butterpollo_stream::{
    stream::reconnect_harness::{Harness, until},
    tls,
    workstation::{
        WorkstationRuntime,
        recovery::{Mutation, Outcome, Recovery},
        runtime::Management,
        worker::{self, Action, Inventory},
    },
};
use host::{
    access::Grant,
    child::{ChildDesktop, ChildSessions},
    provider::{ProviderFrame, ProviderSession},
};
use nightjar_core::{
    http::{
        HostClient,
        native_api::{error::ErrorCode, workstation as api},
    },
    work_clipboard::{Access, Revision},
    work_connection::{self, Channels, ConnectError, Error, Event, Service, WorkTlsConfig},
};
use nightjar_policy::workstation::{
    AttachmentResponse, AttachmentResult, FrameStamp, Phase, PresentationId, Role, Scope,
    WorkOffer,
    windows::{
        Incarnation, Rect, Surface, SurfaceFrame, SurfaceKey, SurfaceKind, SurfaceSnapshot,
        WindowController, WindowId,
    },
};
use serde_json::{Value, json};
use std::{
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn evidence(sample: u64) -> host::IsolationEvidence {
    host::IsolationEvidence {
        sample,
        session: host::SessionEvidence {
            target: host::SessionIdentity {
                provider: "interop".into(),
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
        media: host::MediaBoundary {
            display_lease: 1,
            audio_lease: 2,
            display_bound: true,
            audio_bound: true,
        },
        input: host::InputBoundary {
            desktop_lease: 3,
            targets_worker: true,
            console_isolated: true,
            supported: true,
        },
        clipboard: host::ClipboardBoundary {
            clipboard_lease: 4,
            isolated: true,
        },
        device: host::DeviceBoundary {
            device_lease: 5,
            isolated: true,
        },
    }
}

struct Desktop;
impl ChildDesktop for Desktop {
    fn connect(&mut self, _: u64) -> worker::Result<ChildSessions> {
        Ok(ChildSessions {
            parent: 1,
            child: 2,
        })
    }

    fn recheck(&mut self, generation: u64) -> worker::Result<ChildSessions> {
        self.connect(generation)
    }

    fn pinned_worker(&self, _: u64) -> worker::Result<Option<host::SessionEvidence>> {
        Ok(Some(evidence(1).session))
    }

    fn end(&mut self, _: u64) -> worker::Result<()> {
        Ok(())
    }
}

#[derive(Default)]
struct Child {
    sample: AtomicU64,
    terminal: AtomicBool,
    browser_approved: AtomicBool,
    interrupted: AtomicBool,
    stopped: AtomicBool,
}

impl Recovery for Child {
    fn restore_if_owned(&self, _: &Mutation) -> Result<Outcome> {
        Ok(Outcome::AlreadyReleased)
    }
}

impl worker::Services for Child {
    fn interrupt(&self) {
        self.interrupted.store(true, Ordering::SeqCst);
    }

    fn approved(&self) -> Option<host::catalog::Approved> {
        Some(Default::default())
    }

    fn browser_control(&self, _: &host::Attachment, _: u64) -> bool {
        self.browser_approved.load(Ordering::SeqCst)
    }

    fn observe(&self, _: &ProviderSession) -> worker::Result<host::IsolationEvidence> {
        Ok(evidence(self.sample.fetch_add(1, Ordering::Relaxed) + 2))
    }

    fn first_frame(
        &self,
        s: &ProviderSession,
        presentation: host::PresentationId,
    ) -> worker::Result<ProviderFrame> {
        Ok(ProviderFrame {
            identity: s.identity.clone(),
            presentation,
            sequence: self.sample.fetch_add(1, Ordering::Relaxed) + 2,
        })
    }

    fn effects(&self, _: u64, _: host::Effects) -> worker::Result<()> {
        Ok(())
    }

    fn shutdown(&self, _: u64) -> worker::Result<()> {
        self.stopped.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn revision(&self, _: &ProviderSession) -> worker::Result<Revision> {
        Ok(Revision::MIN)
    }

    fn inventory(&self, _: &ProviderSession) -> worker::Result<Inventory> {
        Ok(Inventory {
            displays: vec![api::WorkDisplay {
                id: 1,
                x: 0,
                y: 0,
                width: 1280,
                height: 720,
                scale_pct: 100,
                orientation: api::WorkOrientation::Landscape,
                primary: true,
            }],
            apps: vec![api::WorkApp {
                app_id: 42,
                state: api::AppState::Running,
                presentation: Some(1),
            }],
            terminal: self
                .terminal
                .load(Ordering::SeqCst)
                .then_some(api::TerminalSummary {
                    app_id: 43,
                    since_unix_ms: 123,
                }),
            ..Default::default()
        })
    }

    fn plan(&self, _: u64, _: &Action) -> worker::Result<Vec<Mutation>> {
        Ok(vec![])
    }

    fn execute(
        &self,
        _: &ProviderSession,
        action: &Action,
        authorized: &dyn Fn() -> bool,
    ) -> worker::Result<()> {
        assert!(matches!(
            action,
            Action::Manage(api::ManageOperation::OpenTerminal {})
        ));
        assert!(authorized());
        self.terminal.store(true, Ordering::SeqCst);
        Ok(())
    }
}

struct Work {
    h: Harness,
    client: HostClient,
    child: Arc<Child>,
    port: u16,
}

impl Work {
    async fn new() -> Result<Self> {
        let h =
            Harness::configured_with(10_000, 1, "", Some(butterpollo_web::native_api::router()))
                .await?;
        let client = common::device(&h, VIEW, &[])?;
        let child = Arc::new(Child::default());
        let socket = TcpListener::bind("127.0.0.1:0")?;
        let port = socket.local_addr()?.port();
        WorkstationRuntime::register_test(&h.h, &evidence(1), child.clone(), socket, Desktop)?;
        let work = Self {
            h,
            client,
            child,
            port,
        };
        work.grant(false);
        Ok(work)
    }

    fn manage(&self, op: Management) -> Value {
        let host = &self.h.h;
        host.work_runtime
            .get()
            .unwrap()
            .management(host, op)
            .unwrap()
    }

    fn access(&self) -> host::access::Snapshot {
        let host = &self.h.h;
        host.work_access
            .snapshot(&host.paired.read().unwrap().clients)
            .unwrap()
    }

    fn grant(&self, terminal: bool) {
        let access = self.access();
        let device = access
            .devices
            .iter()
            .find(|d| d.name == "Nightjar")
            .unwrap();
        self.manage(Management::Grant {
            expected_revision: access.revision,
            id: device.id.clone(),
            grant: Grant {
                view: true,
                control: true,
                clipboard_read: true,
                files_write: true,
                playback: true,
                terminal,
                ..Default::default()
            },
        });
    }

    fn session(
        &self,
        request_id: u64,
        action: SessionAction,
        current: Option<&AttachmentTicket>,
    ) -> SessionReply {
        let status = self.client.workstation_status().unwrap();
        self.client
            .workstation_session(&api::SessionRequest {
                attachment: current
                    .map(|t| t.attachment_token.clone())
                    .unwrap_or_default(),
                generation: current.map_or(status.generation.max(1), |t| t.generation),
                request_id,
                expected_generation: status.generation,
                expected_revision: status.revision,
                action,
            })
            .unwrap()
    }

    fn attach(&self, id: u64, action: SessionAction) -> AttachmentTicket {
        let reply = self.session(id, action, None);
        let SessionReply::Ticket { request_id, ticket } = reply else {
            panic!("expected an attachment, got {reply:?}");
        };
        assert_eq!(request_id, id);
        assert_eq!(ticket.scope, "apps");
        assert_eq!(ticket.role, api::WorkRole::Control);
        assert_eq!(ticket.work_port, self.port);
        assert_eq!(ticket.work_alpn, "rubylight-work/1");
        assert_eq!(ticket.work_alpn.as_bytes(), work_connection::ALPN);
        assert!(ticket.generation > 0 && !ticket.attachment_token.is_empty());
        ticket
    }

    fn release(&self, id: u64, action: SessionAction, current: &AttachmentTicket) {
        let reply = self.session(id, action, Some(current));
        let SessionReply::Ticket { request_id, ticket } = reply else {
            panic!("expected a release acknowledgement, got {reply:?}");
        };
        assert_eq!(request_id, id);
        assert_eq!(ticket.scope, "released");
        assert_eq!(ticket.generation, current.generation);
        assert!(ticket.attachment_token == current.attachment_token);
    }
}

fn permission_required(error: nightjar_core::http::Error) {
    assert_eq!(error.http_status(), Some(403));
    assert_eq!(
        error.api_error().unwrap().code,
        ErrorCode::PermissionRequired
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn controller_reads_child_inventory_and_must_confirm_end_after_handoff() -> Result<()> {
    let work = Work::new().await?;
    let client = &work.client;
    let features = client.native_capabilities()?.features;
    assert!(features.iter().any(|key| key == "workstation.control.v1"));
    assert!(
        !features
            .iter()
            .any(|key| key == "workstation.workspaces.v1")
    );
    let idle = client.workstation_status()?;
    assert_eq!(idle.phase, WorkPhase::Ended);
    assert!(idle.caller.control && !idle.caller.terminal);

    let ticket = work.attach(1, SessionAction::Start {});
    let status = client.workstation_status()?;
    assert_eq!(status.phase, WorkPhase::Active);
    assert_eq!(status.controller.unwrap().device, "Nightjar");
    assert_eq!(status.generation, ticket.generation);
    assert!(
        client
            .native_capabilities()?
            .features
            .iter()
            .any(|key| key == "workstation.workspaces.v1")
    );

    let viewers = client.workstation_viewers(&api::ViewersRequest {
        request_id: 2,
        generation: ticket.generation,
        attachment: ticket.attachment_token.clone(),
        operation: api::ViewersOperation::List {},
    })?;
    assert_eq!(
        (viewers.request_id, viewers.generation),
        (2, ticket.generation)
    );
    assert!(viewers.viewers.is_empty());
    let displays = client.workstation_displays(&api::DisplaysRequest {
        request_id: 3,
        generation: ticket.generation,
        attachment: ticket.attachment_token.clone(),
        operation: api::DisplaysOperation::Get {},
    })?;
    assert_eq!(displays.displays.len(), status.displays as usize);
    assert_eq!(displays.displays[0].width, 1280);
    let list = |t: &AttachmentTicket, request_id| {
        client.workstation_apps(&api::AppsRequest {
            request_id,
            generation: t.generation,
            attachment: t.attachment_token.clone(),
            operation: api::AppsOperation::List {},
        })
    };
    let apps = list(&ticket, 4)?;
    assert_eq!(apps.apps.len(), status.apps as usize);
    assert_eq!(
        (apps.apps[0].app_id, apps.apps[0].state),
        (42, api::AppState::Running)
    );

    let open_terminal = |t: &AttachmentTicket, request_id| {
        client.workstation_manage(&api::ManageRequest {
            request_id,
            generation: t.generation,
            attachment: t.attachment_token.clone(),
            operation: api::ManageOperation::OpenTerminal {},
        })
    };
    permission_required(open_terminal(&ticket, 5).unwrap_err());
    assert!(!work.child.terminal.load(Ordering::SeqCst));

    work.release(6, SessionAction::Handoff {}, &ticket);
    let detached = client.workstation_status()?;
    assert_eq!(detached.phase, WorkPhase::Detached);
    assert!(detached.controller.is_none());

    work.grant(true);
    let resumed = work.attach(7, SessionAction::Resume {});
    assert!(resumed.attachment_token != ticket.attachment_token);
    let stale = list(&ticket, 8).unwrap_err();
    assert_eq!(stale.api_error().unwrap().code, ErrorCode::NotSessionOwner);
    assert!(client.workstation_status()?.caller.terminal);
    assert_eq!(open_terminal(&resumed, 9)?.terminal.unwrap().app_id, 43);
    assert!(work.child.terminal.load(Ordering::SeqCst));

    assert!(matches!(
        work.session(
            10,
            SessionAction::End { confirm_end: false },
            Some(&resumed)
        ),
        SessionReply::Refused {
            request_id: 10,
            reason: api::RefusalReason::ConfirmRequired,
            ..
        }
    ));
    assert_eq!(client.workstation_status()?.phase, WorkPhase::Active);
    assert!(!work.child.stopped.load(Ordering::SeqCst));
    work.release(11, SessionAction::End { confirm_end: true }, &resumed);
    assert!(work.child.stopped.load(Ordering::SeqCst));
    let ended = client.workstation_status()?;
    assert_eq!(ended.phase, WorkPhase::Ended);
    assert!(ended.controller.is_none() && !ended.ready);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn browser_exchanges_only_the_expiring_work_code_once() -> Result<()> {
    let mut work = Work::new().await?;
    // The guest HTTPS listener has its own admission boundary. It never asks
    // the browser for the device certificate used on the native listener.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let local = listener.local_addr()?;
    let router = butterpollo_web::web::guest_router(work.h.h.clone());
    let acceptor = tls::acceptor(&work.h.h.identity, false)?;
    work.h.listeners.push(tokio::spawn(async move {
        loop {
            let (socket, peer) = listener.accept().await?;
            tls::serve_connection(socket, peer, local, router.clone(), Some(acceptor.clone()))
                .await;
        }
    }));
    let origin = format!("https://{local}");
    let request = |code: &str, role: &str| {
        work.h.clients[0]
            .post(format!("{origin}/work/auth"))
            .header("origin", &origin)
            .header("connection", "close")
            .json(&json!({"code":code, "device_name":"Test tab", "requested_role":role}))
    };
    let exchange = |code: &str| request(code, "viewer");

    let ticket = work.attach(1, SessionAction::Start {});
    let issue = api::BrowserRequest {
        request_id: 2,
        generation: ticket.generation,
        attachment: ticket.attachment_token.clone(),
        operation: api::BrowserOperation::Issue { seconds: 60 },
    };
    let now = || {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64
    };
    let earliest = now() + 60_000;
    let issued = work.client.workstation_browser(&issue)?;
    let grant = issued.issued.unwrap();
    assert!((earliest..=now() + 60_000).contains(&grant.expires_unix_ms));
    assert_eq!(issued.grants[0].expires_unix_ms, grant.expires_unix_ms);
    assert!(work.client.workstation_browser(&issue)?.issued.is_none());

    let (cookie, _, _, _) = work.h.h.new_web_session(
        "admin".into(),
        false,
        "Test tab".into(),
        "127.0.0.1".into(),
        None,
    )?;
    // A browser guest link carries a 128-bit hex token, never a Work code.
    let guest = uuid::Uuid::new_v4().simple().to_string();
    for request in [
        exchange(&grant.token).header("cookie", format!("__Host-apollo_session={cookie}")),
        exchange(&grant.token).bearer_auth(&guest),
        exchange(&guest),
        exchange(&cookie),
    ] {
        assert_eq!(request.send().await?.status(), 403);
    }
    let response = exchange(&grant.token).send().await?;
    assert_eq!(response.status(), 200);
    let answer: Value = response.json().await?;
    assert_eq!(answer["role"], "viewer");
    assert_eq!(answer["generation"], ticket.generation);
    assert_eq!(answer["expires_at_ms"], grant.expires_unix_ms);
    assert!(
        answer["grant_token"]
            .as_str()
            .is_some_and(|t| !t.is_empty() && t != grant.token)
    );
    assert_eq!(exchange(&grant.token).send().await?.status(), 403);
    let revoked = work.client.workstation_browser(&api::BrowserRequest {
        request_id: 3,
        operation: api::BrowserOperation::Revoke { token: grant.token },
        ..issue.clone()
    })?;
    assert!(revoked.issued.is_none() && revoked.grants.is_empty());

    let issued = work.client.workstation_browser(&api::BrowserRequest {
        request_id: 4,
        ..issue
    })?;
    let grant = issued.issued.unwrap();
    let control = || request(&grant.token, "controller").send();
    assert_eq!(control().await?.status(), 403);
    work.child.browser_approved.store(true, Ordering::SeqCst);
    let response = control().await?;
    assert_eq!(response.status(), 200);
    let controller: Value = response.json().await?;
    assert_eq!(controller["role"], "controller");
    // Browser Work transport covers video and approved input/lifecycle controls;
    // clipboard, files, playback and microphone stay masked false until wired.
    for (key, granted) in [
        ("control", true),
        ("handoff", true),
        ("manage_audience", true),
        ("restart_workstation", true),
        ("end_workstation", true),
        ("clipboard_read", false),
        ("clipboard_write", false),
        ("files_read", false),
        ("files_write", false),
        ("playback", false),
        ("microphone", false),
    ] {
        assert_eq!(answer["permissions"][key], false, "viewer {key}");
        assert_eq!(controller["permissions"][key], granted, "controller {key}");
    }
    Ok(())
}

// The test desktop has one application surface. Present its metadata to
// Nightjar so that the local user can consent to a clipboard binding.
fn controller(ticket: &AttachmentTicket) -> (WindowController, FrameStamp) {
    let mut windows = WindowController::new();
    windows.negotiate(WorkOffer::Compatible);
    let scope = Scope {
        presentation: PresentationId::new(1),
        role: Role::Control,
    };
    let request = windows.begin_attach(scope).unwrap().request;
    let accepted = windows
        .receive_attachment(AttachmentResponse {
            request: request.request,
            selection_revision: request.selection_revision,
            result: AttachmentResult::Affirmative {
                generation: ticket.generation,
                isolation_verified: true,
                scope,
            },
        })
        .unwrap();
    let stamp = FrameStamp {
        generation: accepted.generation,
        selection_revision: accepted.selection_revision,
        presentation: accepted.scope.presentation,
    };
    let key = SurfaceKey::new(WindowId::new(42), Incarnation::new(1));
    windows
        .apply_snapshot(SurfaceSnapshot {
            stamp,
            revision: 1,
            surfaces: vec![Surface {
                key,
                kind: SurfaceKind::Application,
                parent: None,
                modal: false,
                bounds: Rect {
                    x: 0,
                    y: 0,
                    width: 1280,
                    height: 720,
                },
                scale_pct: 100,
            }],
            focused: Some(key),
        })
        .unwrap();
    windows
        .accept_surface_frame(SurfaceFrame {
            stamp,
            snapshot_revision: 1,
            surface: key,
            revision: 1,
        })
        .unwrap();
    (windows, stamp)
}

fn config(client: &HostClient, ticket: &AttachmentTicket) -> WorkTlsConfig {
    WorkTlsConfig::new(
        "127.0.0.1",
        ticket.work_port,
        client.server_certificate_der().unwrap(),
        client.identity().unwrap().clone(),
        &ticket.attachment_token,
        ticket.generation,
        Role::Control,
    )
}

struct Connection {
    channels: Channels,
    windows: WindowController,
}

impl Connection {
    fn dial(ticket: &AttachmentTicket, config: &WorkTlsConfig) -> Result<Self, ConnectError> {
        let (windows, stamp) = controller(ticket);
        let channels = work_connection::connect(config, &windows, stamp)?;
        Ok(Self { channels, windows })
    }

    fn request_clipboard(&mut self) {
        self.channels
            .begin_clipboard(
                &mut self.windows,
                Access {
                    read: true,
                    ..Default::default()
                },
                Revision::MIN,
            )
            .unwrap();
    }

    fn bound(client: &HostClient, ticket: &AttachmentTicket) -> Result<Self> {
        // Both endpoints require a full TLS 1.3 handshake with the ticket's
        // ALPN. The first authenticated service reply also proves they used
        // the same TLS exporter, attachment token and generation.
        let mut connection = Self::dial(ticket, &config(client, ticket))?;
        connection.request_clipboard();
        let event = connection
            .channels
            .receive(&mut connection.windows, None, |r, _| Ok(r), true)
            .unwrap();
        assert!(
            matches!(event, Some(Event::Bound(route)) if route.service() == Service::Clipboard)
        );
        assert_eq!(connection.windows.session().phase(), Phase::Attached);
        Ok(connection)
    }

    async fn expect_closed(mut self) {
        // Poll without starting a blocking record read. A local I/O timeout
        // would otherwise be indistinguishable from the host closing the socket.
        let id = self.channels.transport().connection_id();
        until(
            "Work listener closed the connection",
            Duration::from_secs(2),
            || match self
                .channels
                .receive(&mut self.windows, None, |r, _| Ok(r), false)
            {
                Ok(None) => false,
                Err(Error::Unavailable) => true,
                Ok(Some(_)) => panic!("unexpected Work traffic after rejection or release"),
                Err(e) => panic!("expected socket closure, got {e:?}"),
            },
        )
        .await;
        assert_eq!(id.strong_count(), 0);
        assert!(
            self.channels
                .transport()
                .route(Service::Clipboard)
                .is_none()
        );
        assert_eq!(self.windows.session().phase(), Phase::Detached);
        assert!(self.windows.snapshot().is_none());
    }
}

async fn host_detached(work: &Work) {
    let local = work.h.h.workspaces.get().unwrap().local_control().unwrap();
    until(
        "controller has left the workstation",
        Duration::from_secs(2),
        || {
            !local.disconnect_pending()
                && local
                    .try_state()
                    .is_some_and(|s| !s.controller && !s.pending)
        },
    )
    .await;
    let state = work.manage(Management::Status);
    assert_eq!(state["session"]["phase"], "detached");
    assert!(state["session"]["controller"].is_null());
    assert!(!work.child.stopped.load(Ordering::SeqCst));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn webauthn_requires_a_verified_child_bridge_even_with_a_control_grant() -> Result<()> {
    for security_key in [false, true] {
        let work = Work::new().await?;
        let access = work.access();
        let device = access
            .devices
            .iter()
            .find(|d| d.name == "Nightjar")
            .unwrap();
        if security_key {
            work.manage(Management::Grant {
                expected_revision: access.revision,
                id: device.id.clone(),
                grant: Grant {
                    security_key,
                    ..device.grant
                },
            });
        }
        let ticket = work.attach(1, SessionAction::Start {});
        assert!(!work.client.workstation_status()?.capabilities.security_key);
        let mut live = Connection::bound(&work.client, &ticket)?;
        live.channels.begin_webauthn(&mut live.windows).unwrap();
        let reply = live
            .channels
            .receive(&mut live.windows, None, |r, _| Ok(r), true)
            .unwrap();
        assert!(matches!(reply, Some(Event::Refused(Service::WebAuthn))));
        assert!(live.channels.transport().route(Service::WebAuthn).is_none());
        assert!(
            live.channels
                .transport()
                .route(Service::Clipboard)
                .is_some()
        );
        work.release(2, SessionAction::Handoff {}, &ticket);
        live.expect_closed().await;
        host_detached(&work).await;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn work_mtls_rejects_the_wrong_host_pin_client_certificate_and_attachment_token() -> Result<()>
{
    let work = Work::new().await?;
    let ticket = work.attach(1, SessionAction::Start {});
    let mut wrong_pin = config(&work.client, &ticket);
    wrong_pin.pinned_host_cert_der = common::client_identity().certificate_der().to_vec();
    assert!(matches!(
        Connection::dial(&ticket, &wrong_pin),
        Err(ConnectError::CertificateMismatch)
    ));

    // With TLS 1.3 the client can finish its handshake before the server
    // verifies the client certificate and returns a fatal alert.
    let mut unpaired = config(&work.client, &ticket);
    unpaired.identity = (*common::client_identity()).clone();
    match Connection::dial(&ticket, &unpaired) {
        Ok(connection) => connection.expect_closed().await,
        Err(ConnectError::Tls(_)) => {}
        Err(e) => panic!("unexpected client certificate error: {e:?}"),
    }
    assert_eq!(work.client.workstation_status()?.phase, WorkPhase::Active);

    // A valid client certificate alone completes TLS. A well-formed but
    // unrelated token must fail on the very first channel request.
    let mut wrong = ticket;
    wrong.attachment_token = uuid::Uuid::new_v4().to_string();
    let mut connection = Connection::dial(&wrong, &config(&work.client, &wrong))?;
    connection.request_clipboard();
    connection.expect_closed().await;
    host_detached(&work).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoking_work_closes_the_live_route_and_rejects_the_same_ticket() -> Result<()> {
    let work = Work::new().await?;
    let ticket = work.attach(1, SessionAction::Start {});
    let live = Connection::bound(&work.client, &ticket)?;
    work.manage(Management::RevokeAll {
        expected_revision: work.access().revision,
    });
    live.expect_closed().await;
    host_detached(&work).await;
    permission_required(work.client.workstation_status().unwrap_err());
    let features = work.client.native_capabilities()?.features;
    for key in ["workstation.control.v1", "workstation.workspaces.v1"] {
        assert!(!features.iter().any(|feature| feature == key), "{key}");
    }
    // Pairing survived, but the revoked attachment must not admit a socket.
    Connection::dial(&ticket, &config(&work.client, &ticket))?
        .expect_closed()
        .await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn handoff_disconnect_and_emergency_disconnect_close_the_work_channel() -> Result<()> {
    let work = Work::new().await?;
    let mut ticket = work.attach(1, SessionAction::Start {});
    for (id, action) in [
        (2, SessionAction::Handoff {}),
        (4, SessionAction::Disconnect {}),
    ] {
        let live = Connection::bound(&work.client, &ticket)?;
        work.release(id, action, &ticket);
        live.expect_closed().await;
        host_detached(&work).await;
        let next = work.attach(id + 1, SessionAction::Resume {});
        assert!(next.attachment_token != ticket.attachment_token);
        ticket = next;
    }

    let live = Connection::bound(&work.client, &ticket)?;
    work.manage(Management::EmergencyDisconnect {
        expected_revision: work.access().revision,
    });
    assert!(work.child.interrupted.load(Ordering::SeqCst));
    live.expect_closed().await;
    host_detached(&work).await;
    assert!(
        work.h
            .h
            .workspaces
            .get()
            .unwrap()
            .local_control()
            .unwrap()
            .requires_local_approval()
    );
    Ok(())
}
