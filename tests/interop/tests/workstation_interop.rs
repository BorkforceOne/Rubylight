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

struct StatPause {
    started: std::sync::mpsc::Sender<()>,
    resume: std::sync::mpsc::Receiver<()>,
}

#[derive(Default)]
struct Child {
    sample: AtomicU64,
    terminal: AtomicBool,
    second: AtomicU64,
    image: AtomicBool,
    uploaded: AtomicBool,
    downloaded: AtomicBool,
    pause_stat: std::sync::Mutex<Option<StatPause>>,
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
    fn playback_available(&self) -> bool {
        true
    }
    fn capabilities(&self) -> api::WorkstationCapabilities {
        api::WorkstationCapabilities {
            multi_app: true,
            files_download: true,
            clipboard_image: true,
            wheel_input: true,
            ..Default::default()
        }
    }
    fn interrupt(&self) {
        self.interrupted.store(true, Ordering::SeqCst);
    }

    fn approved(&self) -> Option<host::catalog::Approved> {
        Some(
            [(42, Default::default()), (44, Default::default())]
                .into_iter()
                .collect(),
        )
    }

    fn provisioned(&self) -> Option<(u64, host::setup::WorkstationProvisioning)> {
        Some((
            9,
            host::setup::WorkstationProvisioning {
                enabled: true,
                shared_folders: vec![host::setup::SharedFolderConfig {
                    id: 7,
                    name: "Documents".into(),
                    path: r"C:\Work".into(),
                    read_only: false,
                }],
                ..Default::default()
            },
        ))
    }
    fn stage_stat(
        &self,
        _: &host::Attachment,
        _: u64,
        _: u64,
    ) -> worker::Result<Option<host::transfer::storage::PinnedSource>> {
        if let Some(pause) = self.pause_stat.lock().unwrap().take() {
            pause.started.send(()).unwrap();
            pause
                .resume
                .recv_timeout(Duration::from_secs(8))
                .expect("revocation blocked on file hashing");
        }
        Ok(None)
    }
    fn browse(
        &self,
        m: &host::Attachment,
        req: &api::FilesRequest,
        _pin: Option<host::transfer::storage::PinnedSource>,
        revision: u64,
        allowed: &dyn Fn() -> bool,
    ) -> worker::Result<api::FilesReply> {
        assert!(allowed());
        let mut reply = api::FilesReply {
            generation: m.generation,
            revision,
            request_id: req.request_id,
            policy_revision: 9,
            shares: vec![],
            entries: vec![],
            entry: None,
            next_cursor: None,
            upload: None,
        };
        let entry = api::FileEntrySummary {
            entry_id: 11,
            name: "abc.txt".into(),
            size: 3,
            is_dir: false,
            version: 17,
            modified_unix_ms: 1,
            sha256: None,
        };
        match &req.operation {
            api::FilesOperation::ListShares {} => reply.shares.push(api::ShareSummary {
                share_id: 7,
                name: "Documents".into(),
                read_only: false,
            }),
            api::FilesOperation::ListDirectory {
                share: 7,
                parent_entry: None,
                cursor: None,
            } => reply.entries.push(entry),
            api::FilesOperation::Stat {
                share: 7,
                entry: 11,
            } => {
                reply.entry = Some(api::FileEntrySummary {
                    sha256: Some(ABC_HEX.into()),
                    ..entry
                })
            }
            api::FilesOperation::PrepareUpload {
                share: 7,
                sha256,
                size: 3,
                ..
            } if sha256 == ABC_HEX => {
                reply.upload = Some(api::PreparedUpload {
                    share_id: 7,
                    source_id: 12,
                    destination_id: 13,
                    version: 18,
                    policy_revision: 9,
                })
            }
            _ => return Err(host::provider::ProviderError::Unavailable),
        }
        Ok(reply)
    }
    fn file(
        &self,
        _: &host::Attachment,
        _: Option<host::transfer::service::Offer>,
        kind: u8,
        download: bool,
    ) -> Option<worker::FileRequest> {
        use host::transfer::{
            service::{DirectFile, Target},
            storage::{PinnedSource, PrivateSlot},
            *,
        };
        use nightjar_core::work_files::Direction;
        assert_eq!(kind, 11);
        let share = ShareId::new(7).ok()?;
        let destination = DestinationId::new(if download { 11 } else { 13 }).ok()?;
        let mut handle = scratch();
        let selection = if download {
            std::io::Write::write_all(&mut handle, b"abc").unwrap();
            std::io::Seek::rewind(&mut handle).unwrap();
            let source = PinnedSource::new(
                handle,
                share,
                SourceId::new(11).ok()?,
                FileVersion::new(17).ok()?,
            )
            .ok()?;
            (
                DirectFile::from_pinned(&source),
                destination,
                Direction::Download,
                Target::Download {
                    source,
                    destination,
                },
            )
        } else {
            let version = FileVersion::new(18).ok()?;
            let staging = PrivateSlot::new(handle, share, destination, version).ok()?;
            (
                DirectFile {
                    share,
                    source: SourceId::new(12).ok()?,
                    version,
                    size: 3,
                    sha256: Sha256Digest::new(abc_digest()),
                },
                destination,
                Direction::Upload,
                Target::Upload {
                    staging,
                    share,
                    destination,
                    version,
                },
            )
        };
        Some(worker::FileRequest::Direct(Box::new(selection)))
    }
    fn downloaded(
        &self,
        _: &host::Attachment,
        _: host::transfer::service::Link,
    ) -> worker::Result<()> {
        assert!(!self.downloaded.swap(true, Ordering::SeqCst));
        Ok(())
    }
    fn committed(&self, _: &host::Attachment, mut file: std::fs::File) -> worker::Result<()> {
        std::io::Seek::rewind(&mut file).unwrap();
        assert_eq!(std::io::read_to_string(file).unwrap(), "abc");
        self.uploaded.store(true, Ordering::SeqCst);
        Ok(())
    }
    fn paste(
        &self,
        _: &ProviderSession,
        revision: Revision,
        item: host::provider::clipboard::Item,
        allowed: &dyn Fn() -> bool,
    ) -> worker::Result<std::result::Result<Revision, host::provider::clipboard::Error>> {
        assert!(allowed());
        assert!(
            matches!(&item,nightjar_core::work_clipboard::Item::Image{width:128,height:256,rgba} if *rgba==vec![137;128*256*4])
        );
        self.image.store(true, Ordering::SeqCst);
        Ok(Ok(Revision::new(revision.get() + 1).unwrap()))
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
            apps: vec![
                api::WorkApp {
                    app_id: 42,
                    state: api::AppState::Running,
                    presentation: Some(1),
                },
                api::WorkApp {
                    app_id: 44,
                    state: if self.second.load(Ordering::SeqCst) == 0 {
                        api::AppState::Closed
                    } else {
                        api::AppState::Running
                    },
                    presentation: std::num::NonZeroU64::new(self.second.load(Ordering::SeqCst))
                        .map(|n| n.get()),
                },
            ],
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
        assert!(authorized());
        match action {
            Action::Manage(api::ManageOperation::OpenTerminal {}) => {
                self.terminal.store(true, Ordering::SeqCst)
            }
            Action::Apps(api::AppsOperation::Launch { app_id: 44 }) => {
                self.second.store(1, Ordering::SeqCst)
            }
            Action::Apps(api::AppsOperation::Transfer {
                app_id: 44,
                presentation,
            }) => self.second.store(*presentation, Ordering::SeqCst),
            Action::Apps(api::AppsOperation::CloseWindow { app_id: 44 }) => {
                self.second.store(0, Ordering::SeqCst)
            }
            _ => return Err(host::provider::ProviderError::Unavailable),
        }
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
    let console = format!("__Host-apollo_session={cookie}");
    let root = work.h.h.assets.join("work");
    std::fs::create_dir_all(&root)?;
    std::fs::write(root.join("index.html"), "Work only")?;
    let get = |path: &str| {
        work.h.clients[0]
            .get(format!("{origin}{path}"))
            .header("origin", &origin)
            .header("cookie", &console)
    };
    let page = get("/work/").send().await?;
    assert_eq!(page.status(), 200);
    assert_eq!(page.text().await?, "Work only");
    assert_eq!(get("/work/signal").send().await?.status(), 403);
    // A browser guest link carries a 128-bit hex token, never a Work code.
    let guest = uuid::Uuid::new_v4().simple().to_string();
    for request in [
        exchange("").header("cookie", &console),
        exchange(&grant.token).bearer_auth(&guest),
        exchange(&guest),
        exchange(&cookie),
    ] {
        assert_eq!(request.send().await?.status(), 403);
    }
    let response = exchange(&grant.token)
        .header("cookie", &console)
        .send()
        .await?;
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
    // The delegate inherits only the issuer's live, verified permissions.
    // The viewer receives no controller services, even with the same issuer.
    for (key, granted) in [
        ("control", true),
        ("handoff", true),
        ("manage_audience", true),
        ("restart_workstation", true),
        ("end_workstation", true),
        ("clipboard_read", true),
        ("clipboard_image", true),
        ("clipboard_write", false),
        ("files_read", false),
        ("files_write", true),
        ("playback", true),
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
    stamp: FrameStamp,
    channels: Channels,
    windows: WindowController,
}

impl Connection {
    fn dial(ticket: &AttachmentTicket, config: &WorkTlsConfig) -> Result<Self, ConnectError> {
        let (windows, stamp) = controller(ticket);
        let channels = work_connection::connect(config, &windows, stamp)?;
        Ok(Self {
            channels,
            windows,
            stamp,
        })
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
    let endpoint = work.h.h.workspaces.get().unwrap();
    let local = endpoint.local_control().unwrap();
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

const ABC_HEX: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
fn abc_digest() -> [u8; 32] {
    std::array::from_fn(|i| u8::from_str_radix(&ABC_HEX[2 * i..2 * i + 2], 16).unwrap())
}
fn scratch() -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .share_mode(0)
        .custom_flags(0x04000000)
        .open(std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()))
        .unwrap()
}
impl Connection {
    fn other(&mut self) -> Vec<u8> {
        let Some(Event::Other(bytes)) = self
            .channels
            .receive(
                &mut self.windows,
                None,
                |_, _| panic!("unexpected clipboard"),
                true,
            )
            .unwrap()
        else {
            panic!("expected a file record")
        };
        bytes
    }
    fn transfer(&mut self, file: nightjar_core::work_files::File, policy: u64) {
        use nightjar_core::work_files::{Direction, Pending};
        let mut handle = scratch();
        if file.direction == Direction::Upload {
            std::io::Write::write_all(&mut handle, b"abc").unwrap();
            std::io::Seek::rewind(&mut handle).unwrap();
        }
        let pending = Pending::new(self.windows.session(), self.stamp, file, handle).unwrap();
        let pending = self
            .channels
            .begin_direct_file(&mut self.windows, pending, policy)
            .unwrap();
        let reply = self.other();
        let mut tx = self
            .channels
            .finish_direct_file(&mut self.windows, pending, &reply)
            .unwrap();
        match file.direction {
            Direction::Download => {
                let data = self.other();
                let ack = tx.download(self.windows.session(), &data).unwrap();
                self.channels.transport().send(&ack).unwrap();
            }
            Direction::Upload => {
                let data = tx.upload(self.windows.session()).unwrap();
                self.channels.transport().send(&data).unwrap();
                let ack = self.other();
                tx.acknowledge(self.windows.session(), &ack).unwrap();
            }
        }
        let finish = tx.finish(self.windows.session()).unwrap();
        self.channels.transport().send(&finish).unwrap();
        let confirmation = self.other();
        let file = tx.commit(self.windows.session(), &confirmation).unwrap();
        if let Some(file) = file {
            assert_eq!(std::io::read_to_string(file).unwrap(), "abc");
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn work_apps_image_and_direct_files_require_live_controller_grants() -> Result<()> {
    use nightjar_core::{
        work_clipboard::{Format, Item},
        work_files::{Direction, File},
    };
    let work = Work::new().await?;
    let access = work.access();
    let device = access
        .devices
        .iter()
        .find(|d| d.name == "Nightjar")
        .unwrap();
    work.manage(Management::Grant {
        expected_revision: access.revision,
        id: device.id.clone(),
        grant: Grant {
            files_read: true,
            clipboard_write: true,
            ..device.grant
        },
    });
    let t = work.attach(1, SessionAction::Start {});
    let caps = work.client.workstation_status()?.capabilities;
    assert!(caps.multi_app && caps.wheel_input && caps.files_download && caps.clipboard_image);
    let apps = |id, operation| {
        work.client.workstation_apps(&api::AppsRequest {
            request_id: id,
            attachment: t.attachment_token.clone(),
            generation: t.generation,
            operation,
        })
    };
    let launched = apps(2, api::AppsOperation::Launch { app_id: 44 })?;
    assert_eq!(
        launched
            .apps
            .iter()
            .filter(|a| a.state == api::AppState::Running)
            .count(),
        2
    );
    assert_eq!(
        apps(
            3,
            api::AppsOperation::Transfer {
                app_id: 44,
                presentation: 3
            }
        )?
        .apps[1]
            .presentation,
        Some(3)
    );
    assert_eq!(
        apps(4, api::AppsOperation::CloseWindow { app_id: 44 })?.apps[1].state,
        api::AppState::Closed
    );
    permission_required(apps(5, api::AppsOperation::Launch { app_id: 43 }).unwrap_err());
    let mut live = Connection::dial(&t, &config(&work.client, &t))?;
    live.channels.set_capabilities(caps);
    live.channels
        .begin_clipboard(
            &mut live.windows,
            Access {
                read: true,
                write: true,
                ..Default::default()
            },
            Revision::MIN,
        )
        .unwrap();
    let Some(Event::Bound(route)) = live
        .channels
        .receive(
            &mut live.windows,
            None,
            |_, _| panic!("unexpected paste"),
            true,
        )
        .unwrap()
    else {
        panic!("missing clipboard approval")
    };
    live.channels
        .copy(
            &mut live.windows,
            &route,
            Revision::new(2).unwrap(),
            Format::Image,
            |_, _| {
                Ok(Item::Image {
                    width: 128,
                    height: 256,
                    rgba: vec![137; 128 * 256 * 4],
                })
            },
        )
        .unwrap();
    until("child received image", Duration::from_secs(3), || {
        work.child.image.load(Ordering::SeqCst)
    })
    .await;
    let files = |id, operation| {
        work.client.workstation_files(&api::FilesRequest {
            request_id: id,
            attachment: t.attachment_token.clone(),
            generation: t.generation,
            operation,
        })
    };
    let shares = files(6, api::FilesOperation::ListShares {})?;
    assert_eq!(shares.shares[0].share_id, 7);
    let entries = files(
        7,
        api::FilesOperation::ListDirectory {
            share: 7,
            parent_entry: None,
            cursor: None,
        },
    )?;
    let stat = files(
        8,
        api::FilesOperation::Stat {
            share: 7,
            entry: entries.entries[0].entry_id,
        },
    )?;
    let item = stat.entry.unwrap();
    assert_eq!(item.sha256.as_deref(), Some(ABC_HEX));
    live.transfer(
        File {
            direction: Direction::Download,
            share: 7,
            source: item.entry_id,
            version: item.version,
            destination: item.entry_id,
            size: item.size,
            sha256: abc_digest(),
        },
        stat.policy_revision,
    );
    assert!(work.child.downloaded.load(Ordering::SeqCst));
    let upload = files(
        9,
        api::FilesOperation::PrepareUpload {
            share: 7,
            parent_entry: None,
            name: "upload.txt".into(),
            size: 3,
            sha256: ABC_HEX.into(),
        },
    )?
    .upload
    .unwrap();
    live.transfer(
        File {
            direction: Direction::Upload,
            share: upload.share_id,
            source: upload.source_id,
            version: upload.version,
            destination: upload.destination_id,
            size: 3,
            sha256: abc_digest(),
        },
        upload.policy_revision,
    );
    assert!(work.child.uploaded.load(Ordering::SeqCst));
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn revoke_during_stat_prevents_registration_without_waiting_for_hashing() -> Result<()> {
    let work = Work::new().await?;
    let access = work.access();
    let device = access
        .devices
        .iter()
        .find(|d| d.name == "Nightjar")
        .unwrap();
    work.manage(Management::Grant {
        expected_revision: access.revision,
        id: device.id.clone(),
        grant: Grant {
            files_read: true,
            ..device.grant
        },
    });
    let t = work.attach(1, SessionAction::Start {});
    let request = api::FilesRequest {
        request_id: 2,
        attachment: t.attachment_token,
        generation: t.generation,
        operation: api::FilesOperation::Stat {
            share: 7,
            entry: 11,
        },
    };
    let (started, waiting) = std::sync::mpsc::channel();
    let (release, resume) = std::sync::mpsc::channel();
    *work.child.pause_stat.lock().unwrap() = Some(StatPause { started, resume });
    let client = &work.client;
    std::thread::scope(|scope| {
        let stat = scope.spawn(|| client.workstation_files(&request));
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        work.manage(Management::RevokeAll {
            expected_revision: work.access().revision,
        });
        release.send(()).unwrap();
        assert!(stat.join().unwrap().is_err());
    });
    Ok(())
}
