//! Test-only child and worker. No sign-in, application launch, system input,
//! audio hardware or graphics device is required by these loopback checks.
use super::*;
use butterpollo_stream::workstation::services::{self, BrowserPeers, BrowserSession};
use butterpollo_stream::workstation::{
    WorkstationRuntime,
    recovery::{Mutation, Outcome, Recovery},
    worker::{self, Action, Inventory},
};
use butterpollo_webrtc::workstation::Peers;
use host::{
    child::{ChildDesktop, ChildSessions},
    provider::{ProviderFrame, ProviderSession},
};
use std::{
    net::TcpListener,
    sync::atomic::{AtomicU64, Ordering},
};

fn evidence(n: u64) -> host::IsolationEvidence {
    host::IsolationEvidence {
        sample: n,
        session: host::SessionEvidence {
            target: host::SessionIdentity {
                provider: "test".into(),
                session_id: 2,
                account: "account".into(),
                logon_id: 7,
                desktop: "default".into(),
                worker_pid: 11,
                worker_created: 12,
            },
            console_session_id: 1,
            console_account: "account".into(),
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
    fn recheck(&mut self, g: u64) -> worker::Result<ChildSessions> {
        self.connect(g)
    }
    fn pinned_worker(&self, _: u64) -> worker::Result<Option<host::SessionEvidence>> {
        Ok(Some(evidence(1).session))
    }
    fn end(&mut self, _: u64) -> worker::Result<()> {
        Ok(())
    }
}
struct Stub(AtomicU64, Peers);
impl Recovery for Stub {
    fn restore_if_owned(&self, _: &Mutation) -> anyhow::Result<Outcome> {
        Ok(Outcome::AlreadyReleased)
    }
}
impl worker::Services for Stub {
    fn interrupt(&self) {}
    fn signal(
        &self,
        member: &host::Attachment,
        visit: u64,
        control: bool,
        deadline: std::time::Instant,
        message: &Value,
    ) -> worker::Result<Option<Value>> {
        assert!(!control);
        let session = BrowserSession {
            member: member.clone(),
            control,
            size: (640, 480),
            current: Arc::new(move || std::time::Instant::now() < deadline),
            input: Arc::new(|_, _| panic!("viewer routed input")),
            connected: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            release: Arc::new(|| {}),
        };
        let response = self.1.signal(visit, session.clone(), message).unwrap();
        if message["type"] == "work-attach" {
            assert!(self.1.pending(member));
            assert!(self.1.signal(visit, session, message).is_err());
        }
        Ok(response)
    }
    fn close_browser(&self, visit: u64) {
        self.1.close(visit);
    }
    fn approved(&self) -> Option<host::catalog::Approved> {
        Some(Default::default())
    }
    fn observe(&self, _: &ProviderSession) -> worker::Result<host::IsolationEvidence> {
        Ok(evidence(self.0.fetch_add(1, Ordering::Relaxed)))
    }
    fn first_frame(
        &self,
        s: &ProviderSession,
        presentation: host::PresentationId,
    ) -> worker::Result<ProviderFrame> {
        Ok(ProviderFrame {
            identity: s.identity.clone(),
            presentation,
            sequence: self.0.fetch_add(1, Ordering::Relaxed),
        })
    }
    fn effects(&self, _: u64, _: host::Effects) -> worker::Result<()> {
        Ok(())
    }
    fn shutdown(&self, _: u64) -> worker::Result<()> {
        Ok(())
    }
    fn inventory(&self, _: &ProviderSession) -> worker::Result<Inventory> {
        Ok(Inventory {
            processes: vec![wire::ProcessSummary {
                pid: 42,
                created_unix_ms: 123,
                kind: wire::ProcessKind::App,
            }],
            ..Default::default()
        })
    }
    fn plan(&self, _: u64, _: &Action) -> worker::Result<Vec<Mutation>> {
        Ok(vec![])
    }
    fn execute(
        &self,
        _: &ProviderSession,
        a: &Action,
        allowed: &dyn Fn() -> bool,
    ) -> worker::Result<()> {
        assert!(allowed());
        assert!(matches!(
            a,
            Action::Manage(wire::ManageOperation::TerminateProcess {
                pid: 42,
                created_unix_ms: 123
            })
        ));
        Ok(())
    }
}
pub(super) fn register(s: &Setup) {
    let services = Arc::new(Stub(
        AtomicU64::new(2),
        Peers::new("127.0.0.1".parse().unwrap()),
    ));
    let mut bad = evidence(1);
    bad.input.console_isolated = false;
    let bind = || TcpListener::bind("127.0.0.1:0").unwrap();
    assert!(
        WorkstationRuntime::register_test(s.host(), &bad, services.clone(), bind(), Desktop)
            .is_err()
    );
    assert!(s.host().work_runtime.get().is_none() && s.host().workspaces.get().is_none());
    WorkstationRuntime::register_test(s.host(), &evidence(1), services, bind(), Desktop).unwrap();
}
async fn start(s: &Setup) -> wire::AttachmentTicket {
    grant_work(s, true, false, false);
    let req = session_body("", 1, 0, 0, json!({"action":"start"}));
    let reply = post_json(s, &s.connection, wire::SESSION_PATH, req.clone()).await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.text());
    assert_eq!(reply.json()["result"], "ticket");
    assert_eq!(
        post_json(s, &s.connection, wire::SESSION_PATH, req)
            .await
            .json(),
        reply.json()
    );
    serde_json::from_value(reply.json()["ticket"].clone()).unwrap()
}
fn request(ticket: &wire::AttachmentTicket, id: u64, operation: Value) -> Value {
    json!({"request_id":id,"attachment":ticket.attachment_token,"generation":ticket.generation,"operation":operation})
}
#[tokio::test]
async fn paired_tls_binds_microphone_refusal_and_detaches_on_close() {
    let s = Setup::with(VIEW_BIT);
    let ticket = start(&s).await;
    assert_eq!(ticket.work_alpn, wire::WORK_ALPN);
    butterpollo_stream::workstation::listener::loopback_test(s.host(), &ticket).unwrap();
    let after = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status = call(&s, &s.connection, "GET", wire::STATUS_PATH, b"")
                .await
                .json();
            if status["phase"] == "detached" {
                break status;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let req = session_body(
        "",
        2,
        after["generation"].as_u64().unwrap(),
        after["revision"].as_u64().unwrap(),
        json!({"action":"resume"}),
    );
    let resumed = post_json(&s, &s.connection, wire::SESSION_PATH, req)
        .await
        .json();
    assert_eq!(resumed["result"], "ticket");
    assert_ne!(
        resumed["ticket"]["attachment_token"],
        ticket.attachment_token
    );
    post_json(
        &s,
        &s.connection,
        wire::APPS_PATH,
        request(&ticket, 3, json!({"op":"list"})),
    )
    .await
    .assert_error(409, "not_session_owner");
}
#[tokio::test]
async fn live_operations_require_the_exact_ticket_pid_and_creation_time() {
    let s = Setup::with(VIEW_BIT);
    let t = start(&s).await;
    for (id, path, op) in [
        (2, wire::APPS_PATH, "list"),
        (3, wire::DISPLAYS_PATH, "get"),
        (4, wire::VIEWERS_PATH, "list"),
        (5, wire::MANAGE_PATH, "list_processes"),
    ] {
        let r = post_json(&s, &s.connection, path, request(&t, id, json!({"op":op}))).await;
        assert_eq!(r.status, StatusCode::OK, "{}", r.text());
        assert_eq!(r.json()["generation"], t.generation);
    }
    for (id, stamp, expected) in [(6, 122, false), (7, 123, true)] {
        let r = post_json(
            &s,
            &s.connection,
            wire::MANAGE_PATH,
            request(
                &t,
                id,
                json!({"op":"terminate_process","pid":42,"created_unix_ms":stamp}),
            ),
        )
        .await;
        assert_eq!(r.status == StatusCode::OK, expected, "{}", r.text());
    }
}

async fn web(
    s: &Setup,
    path: &str,
    body: Option<Value>,
    login: Option<&(String, String)>,
) -> Reply {
    use butterpollo_web::web::{guest_router, router};
    let router = if path.starts_with("/work/") {
        guest_router(s.host().clone())
    } else {
        router(s.host().clone())
    };
    let mut request = Request::builder()
        .method(if body.is_some() { "POST" } else { "GET" })
        .uri(path)
        .header("host", "test")
        .header("origin", "https://test")
        .header("content-type", "application/json");
    if let Some((cookie, csrf)) = login {
        request = request
            .header("cookie", cookie)
            .header("x-csrf-token", csrf);
    }
    let result = router
        .layer(Extension(s.connection.clone()))
        .oneshot(
            request
                .body(body.map_or_else(Body::empty, |v| Body::from(v.to_string())))
                .unwrap(),
        )
        .await
        .unwrap();
    let (parts, body) = result.into_parts();
    Reply {
        status: parts.status,
        headers: parts.headers,
        body: to_bytes(body, 1 << 20).await.unwrap().to_vec(),
    }
}
fn login(s: &Setup) -> (String, String) {
    use butterpollo_session::state::Credentials;
    s.host()
        .save_credentials(&Credentials::new("admin".into(), "test-work").unwrap())
        .unwrap();
    let (cookie, _, csrf, _) = s
        .host()
        .new_web_session(
            "admin".into(),
            false,
            "test".into(),
            "127.0.0.1".into(),
            None,
        )
        .unwrap();
    (format!("__Host-apollo_session={cookie}"), csrf)
}

#[tokio::test]
async fn console_security_key_requires_control_and_cannot_enable_an_unverified_bridge() {
    let s = Setup::with(VIEW_BIT);
    let auth = login(&s);
    grant_work(&s, true, false, false);
    let get = || web(&s, "/api/workstations", None, Some(&auth));
    let before = get().await.json();
    let device = &before["access"]["devices"][0];
    assert_eq!(device["grant"]["security_key"], false);
    let set = |control: bool| {
        let mut grant = device["grant"].clone();
        grant["control"] = json!(control);
        grant["security_key"] = json!(true);
        web(
            &s,
            "/api/workstations",
            Some(json!({
                "op":"grant", "expected_revision":before["access"]["revision"],
                "id":device["id"], "grant":grant
            })),
            Some(&auth),
        )
    };
    assert_eq!(set(false).await.status, StatusCode::BAD_REQUEST);
    assert_eq!(set(true).await.status, StatusCode::OK);
    let after = get().await.json();
    assert_eq!(after["access"]["devices"][0]["grant"]["security_key"], true);
    let status = call(&s, &s.connection, "GET", wire::STATUS_PATH, b"")
        .await
        .json();
    let status: wire::Status = serde_json::from_value(status).unwrap();
    assert!(status.caller.has_security_key());
    assert!(!status.capabilities.security_key);
}

#[tokio::test]
async fn console_management_checks_revision_and_generation() {
    let s = Setup::with(VIEW_BIT);
    let auth = login(&s);
    let get = || web(&s, "/api/workstations", None, Some(&auth));
    let post = |body| web(&s, "/api/workstations", Some(body), Some(&auth));
    assert_eq!(get().await.json()["enabled"], false);
    let t = start(&s).await;
    let status = get().await.json();
    assert_eq!(status["enabled"], true);
    assert_eq!(status["session"]["generation"], t.generation);
    assert_eq!(status["processes"][0]["start_time_ms"], 123);
    let rev = status["access"]["revision"].as_u64().unwrap();
    let prefs = json!({"op":"profile","expected_revision":rev,"profile":"custom","custom_profile":{"max_fps":45,"bandwidth_mbps":18}});
    assert_eq!(post(prefs.clone()).await.json()["profile"], "custom");
    assert_eq!(post(prefs).await.status, StatusCode::CONFLICT);
    let idle = json!({"op":"idle_policy","expected_revision":rev+1,"idle_policy":{"mode":"auto_detach","timeout_minutes":10,"disconnect_on_lock":true}});
    assert_eq!(
        post(idle).await.json()["idle_policy"]["timeout_minutes"],
        10
    );
    let disconnect = |generation| json!({"op":"disconnect_controller","expected_revision":rev+2,"generation":generation});
    assert_eq!(
        post(disconnect(t.generation + 1)).await.status,
        StatusCode::CONFLICT
    );
    assert_eq!(post(disconnect(t.generation)).await.status, StatusCode::OK);
    let detached = get().await.json();
    assert_eq!(detached["session"]["phase"], "detached");
    assert_eq!(post(json!({"op":"end_session","expected_revision":rev+3,"generation":detached["session"]["generation"]})).await.status,StatusCode::OK);
    assert_eq!(get().await.json()["session"]["phase"], "idle");
}

#[tokio::test]
async fn browser_exchange_rejects_cookies_guest_tokens_and_replay_then_revokes_live_socket() {
    use butterpollo_webrtc::test_support::Ws;
    butterpollo_webrtc::sdp::testing::install_crypto();
    let s = Setup::with(VIEW_BIT);
    let auth = login(&s);
    let root = s.host().assets.join("work");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("index.html"), "Work only").unwrap();
    std::fs::write(s.host().assets.join("index.html"), "Admin only").unwrap();
    let page = web(&s, "/work/", None, None).await;
    assert_eq!(page.text(), "Work only");
    assert!(
        page.headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store")
    );
    assert_eq!(
        web(&s, "/work/", None, Some(&auth)).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        web(&s, "/work/?token=guest", None, None).await.status,
        StatusCode::FORBIDDEN
    );
    let exchange =
        |code: Value| json!({"code":code,"device_name":"Test tab","requested_role":"viewer"});
    let attempt = |body| web(&s, "/work/auth", Some(body), None);
    assert_eq!(
        attempt(exchange(json!("guest"))).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        web(&s, "/work/signal", None, None).await.status,
        StatusCode::FORBIDDEN
    );
    let t = start(&s).await;
    let issued = post_json(
        &s,
        &s.connection,
        wire::BROWSER_PATH,
        request(&t, 2, json!({"op":"issue","seconds":60})),
    )
    .await
    .json();
    let code = issued["issued"]["token"].clone();
    assert!(code.is_string());
    let replay = post_json(
        &s,
        &s.connection,
        wire::BROWSER_PATH,
        request(&t, 2, json!({"op":"issue","seconds":60})),
    )
    .await
    .json();
    assert!(replay["issued"].is_null());
    assert_eq!(replay["grants"].as_array().unwrap().len(), 1);
    assert_eq!(
        attempt(json!({"code":code,"device_name":"Test tab","requested_role":"controller"}))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        web(&s, "/work/auth", Some(exchange(code.clone())), Some(&auth))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        attempt(exchange(json!("guest"))).await.status,
        StatusCode::FORBIDDEN
    );
    let reply = attempt(exchange(code.clone())).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.headers[header::CACHE_CONTROL], "no-store");
    let grant = reply.json();
    assert_ne!(grant["grant_token"], code);
    assert_eq!(
        attempt(exchange(code.clone())).await.status,
        StatusCode::FORBIDDEN
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router =
        butterpollo_web::web::guest_router(s.host().clone()).layer(Extension(s.connection.clone()));
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let mut ws = Ws::connect_with(
        addr,
        "/work/signal",
        "Origin: https://test\r\nSec-WebSocket-Protocol: rubylight.work.v1\r\n",
    )
    .await;
    ws.send(json!({"version":2,"type":"work-authenticate","grant_token":grant["grant_token"],"role":"viewer","generation":t.generation})).await;
    ws.expect("work-authenticated").await;
    ws.send(json!({"version":2,"type":"work-attach","generation":t.generation,"presentation_id":"apps"})).await;
    loop {
        let response = ws.next().await.unwrap();
        if response["type"] == "offer" {
            let offer = response["sdp"].as_str().unwrap();
            assert!(
                offer.contains("m=video")
                    && offer.contains("m=application")
                    && !offer.contains("m=audio")
            );
            use butterpollo_webrtc::sdp::{VideoCodec, testing};
            let udp = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let local = udp.local_addr().unwrap();
            let mut client = testing::client(&testing::spec(VideoCodec::H264, false), local);
            let answer = testing::answer(&mut client, offer);
            ws.send(json!({"version":2,"type":"answer","sdp":answer}))
                .await;
            tokio::time::timeout(Duration::from_secs(8),async{
                use str0m::{Output,Input,Event,net::{Protocol,Receive}};
                use std::time::Instant;
                let mut buf=vec![0;65536];
                let mut ordered=None;
                loop{
                    match client.poll_output().unwrap(){
                        Output::Transmit(packet)=>{udp.send_to(&packet.contents,packet.destination).await.unwrap();}
                        Output::Timeout(until)=>{
                            let input=tokio::select!{
                                r=udp.recv_from(&mut buf)=>{
                                    let (n,from)=r.unwrap();
                                    let received=Receive::new(Protocol::Udp,from,local,&buf[..n]).unwrap();
                                    Input::Receive(Instant::now(),received)
                                }
                                _=tokio::time::sleep_until(until.into())=>Input::Timeout(Instant::now()),
                            };
                            client.handle_input(input).unwrap();
                        }
                        Output::Event(Event::ChannelOpen(id,label))=>{
                            assert_eq!(label,"work-control");
                            assert!(client.channel(id).unwrap().config().unwrap().ordered);
                            ordered=Some(id);
                        }
                        Output::Event(Event::ChannelData(data))=>{
                            assert_eq!(ordered,Some(data.id));
                            assert!(!data.binary);
                            assert_eq!(serde_json::from_slice::<Value>(&data.data).unwrap()["type"],"work-ready");
                            break;
                        }
                        _=>{}
                    }
                }
            }).await.unwrap();
            break;
        }
        assert_eq!(response["type"], "audience-updated");
    }
    let revoked = post_json(
        &s,
        &s.connection,
        wire::BROWSER_PATH,
        request(&t, 3, json!({"op":"revoke","token":code})),
    )
    .await;
    assert_eq!(revoked.status, StatusCode::OK);
    while let Some(message) = ws.next().await {
        assert_eq!(message["type"], "audience-updated");
    }
    server.abort();
}

#[tokio::test]
async fn only_an_invited_paired_viewer_can_watch_and_removal_retires_the_visit() {
    let s = Setup::with(VIEW_BIT);
    let owner = start(&s).await;
    let other = other_device(&s.f, VIEW_BIT, true);
    let key = {
        let roster = s.host().paired.read().unwrap();
        let snapshot = s.host().work_access.snapshot(&roster.clients).unwrap();
        let id = snapshot
            .devices
            .iter()
            .find(|d| d.name == "Other device")
            .unwrap()
            .id
            .clone();
        s.host()
            .work_access
            .update(
                &roster.clients,
                host::access::Update::Grant {
                    expected_revision: snapshot.revision,
                    id: id.clone(),
                    grant: host::access::Grant::view_only(),
                },
            )
            .unwrap();
        id
    };
    let watch = |id, rev| {
        post_json(
            &s,
            &other,
            wire::SESSION_PATH,
            session_body("", id, owner.generation, rev, json!({"action":"watch"})),
        )
    };
    let revision = call(&s, &other, "GET", wire::STATUS_PATH, b"").await.json()["revision"]
        .as_u64()
        .unwrap();
    watch(1, revision)
        .await
        .assert_error(403, "permission_required");
    let viewers = |id, op| {
        post_json(
            &s,
            &s.connection,
            wire::VIEWERS_PATH,
            request(&owner, id, op),
        )
    };
    let invitation = viewers(2, json!({"op":"invite","device":key})).await;
    assert_eq!(invitation.status, StatusCode::OK, "{}", invitation.text());
    let joined = watch(2, invitation.json()["revision"].as_u64().unwrap()).await;
    assert_eq!(joined.status, StatusCode::OK, "{}", joined.text());
    let viewer: wire::AttachmentTicket =
        serde_json::from_value(joined.json()["ticket"].clone()).unwrap();
    assert_eq!(viewer.role, wire::WorkRole::Viewer);
    post_json(
        &s,
        &other,
        wire::MANAGE_PATH,
        request(&viewer, 3, json!({"op":"list_processes"})),
    )
    .await
    .assert_error(403, "permission_required");
    let list = viewers(3, json!({"op":"list"})).await.json();
    let visit = list["viewers"][0]["visit"].as_u64().unwrap();
    let removed = viewers(4, json!({"op":"remove","viewer":visit})).await;
    assert_eq!(removed.json()["viewers"], json!([]));
    watch(4, removed.json()["revision"].as_u64().unwrap())
        .await
        .assert_error(403, "permission_required");
    post_json(
        &s,
        &other,
        wire::APPS_PATH,
        request(&viewer, 5, json!({"op":"list"})),
    )
    .await
    .assert_error(409, "not_session_owner");
}

#[tokio::test]
async fn emergency_disconnect_fences_access_and_preserves_the_child_session() {
    let s = Setup::with(VIEW_BIT);
    let auth = login(&s);
    let owner = start(&s).await;
    let snapshot = web(&s, "/api/workstations", None, Some(&auth)).await.json();
    let result = web(&s, "/api/workstations",
        Some(json!({"op":"emergency_disconnect", "expected_revision":snapshot["access"]["revision"]})),
        Some(&auth)).await;
    assert_eq!(result.status, StatusCode::OK, "{}", result.text());
    let control = s.host().workspaces.get().unwrap().local_control().unwrap();
    assert!(control.requires_local_approval() || control.disconnect_pending());
    tokio::time::timeout(Duration::from_secs(5), async {
        while control.disconnect_pending() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let status = web(&s, "/api/workstations", None, Some(&auth)).await.json();
    assert_eq!(status["session"]["phase"], "detached");
    assert!(status["session"]["controller"].is_null());
    assert_eq!(status["access"]["emergency"], "approval_required");
    assert_eq!(status["processes"][0]["pid"], 42);
    let stale = post_json(
        &s,
        &s.connection,
        wire::APPS_PATH,
        request(&owner, 2, json!({"op":"list"})),
    )
    .await;
    assert_ne!(stale.status, StatusCode::OK);
}

#[tokio::test]
async fn workstation_windows_policy_rejects_claimed_isolation_before_registration() {
    let s = Setup::with(ALL);
    let bind = "127.0.0.1".parse().unwrap();
    let policy = s.host().directory.join("workstation-windows.json");
    std::fs::write(&policy,br#"{"enabled":true,"port":55421,"applications":[{"id":1,"path":"app.exe"}],"evidence":true}"#).unwrap();
    services::start(s.host(), bind, Arc::new(Peers::new(bind)));
    tokio::time::timeout(Duration::from_secs(5), async {
        while !services::readiness(&s.host().directory).starts_with("Review") {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(s.host().work_runtime.get().is_none() && s.host().workspaces.get().is_none());
    let caps = api(&s.f, &s.connection, "GET", "/capabilities").await;
    let capabilities: Capabilities = serde_json::from_slice(&caps.body).unwrap();
    assert!(
        !capabilities
            .features
            .iter()
            .any(|k| k == feature::WORKSTATION_CONTROL)
    );
    for (method, path) in routes() {
        call(&s, &s.connection, method, path, b"{}")
            .await
            .assert_error(403, "permission_required");
    }
}
