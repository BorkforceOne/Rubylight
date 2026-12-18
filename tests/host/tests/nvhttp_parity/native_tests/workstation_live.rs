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
struct Stub {
    next: AtomicU64,
    peers: Peers,
    desktop_enabled: bool,
    allow_browser_control: bool,
    fail_next_prepare: Arc<std::sync::atomic::AtomicBool>,
    scope: std::sync::Mutex<String>,
}
impl Stub {
    fn new(
        desktop_enabled: bool,
        allow_browser_control: bool,
        fail_next_prepare: Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        Self {
            next: AtomicU64::new(2),
            peers: Peers::new("127.0.0.1".parse().unwrap()),
            desktop_enabled,
            allow_browser_control,
            fail_next_prepare,
            scope: std::sync::Mutex::new("apps".into()),
        }
    }
}
impl Recovery for Stub {
    fn restore_if_owned(&self, _: &Mutation) -> anyhow::Result<Outcome> {
        Ok(Outcome::AlreadyReleased)
    }
}
impl worker::Services for Stub {
    fn interrupt(&self) {}
    fn approve_browser(&self, _owner: &host::Attachment, _visit: u64) -> bool {
        self.allow_browser_control
    }
    fn browser_control(&self, _owner: &host::Attachment, _visit: u64) -> bool {
        self.allow_browser_control
    }
    fn capabilities(&self) -> wire::WorkstationCapabilities {
        wire::WorkstationCapabilities {
            pen_input: true,
            desktop_presentation: self.desktop_enabled,
            ..Default::default()
        }
    }
    fn presentation(&self) -> String {
        self.scope.lock().unwrap().clone()
    }
    fn prepare_presentation(
        &self,
        _member: &host::Attachment,
        scope: &str,
    ) -> worker::Result<worker::PreparedPresentation> {
        if self.fail_next_prepare.swap(false, Ordering::AcqRel) {
            return Err(host::provider::ProviderError::Unavailable);
        }
        if scope == "desktop" && !self.desktop_enabled {
            return Err(host::provider::ProviderError::Unavailable);
        }
        Ok(worker::PreparedPresentation {
            scope: scope.into(),
            selected_id: if scope == "desktop" { 1 } else { 0 },
            browser_app: 0,
            surface_size: None,
        })
    }
    fn commit_presentation(&self, prepared: worker::PreparedPresentation) {
        *self.scope.lock().unwrap() = prepared.scope;
    }
    fn signal(
        self: Arc<Self>,
        member: &host::Attachment,
        visit: u64,
        control: bool,
        deadline: std::time::Instant,
        message: &Value,
    ) -> worker::Result<Option<Value>> {
        if !self.allow_browser_control {
            assert!(!control);
        }
        let session = BrowserSession {
            access: None,
            member: member.clone(),
            control,
            surface: Arc::new(std::sync::RwLock::new(
                butterpollo_stream::workstation::services::BrowserSurface {
                    revision: 1,
                    size: (640, 480),
                },
            )),
            current: Arc::new(move || std::time::Instant::now() < deadline),
            input: Arc::new(|_, _| panic!("viewer routed input")),
            connected: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            release: Arc::new(|| {}),
        };
        let response = self.peers.signal(visit, session.clone(), message).unwrap();
        if message["type"] == "work-attach" {
            assert!(self.peers.pending(member));
            assert!(self.peers.signal(visit, session, message).is_err());
        }
        Ok(response)
    }
    fn close_browser(&self, visit: u64) {
        self.peers.close(visit);
    }
    fn approved(&self) -> Option<host::catalog::Approved> {
        Some(Default::default())
    }
    fn observe(&self, _: &ProviderSession) -> worker::Result<host::IsolationEvidence> {
        Ok(evidence(self.next.fetch_add(1, Ordering::Relaxed)))
    }
    fn first_frame(
        &self,
        s: &ProviderSession,
        presentation: host::PresentationId,
    ) -> worker::Result<ProviderFrame> {
        Ok(ProviderFrame {
            identity: s.identity.clone(),
            presentation,
            sequence: self.next.fetch_add(1, Ordering::Relaxed),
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
    let _ = register_stub_with(s, false, false);
}
fn register_stub_with(
    s: &Setup,
    desktop_enabled: bool,
    allow_browser_control: bool,
) -> Arc<std::sync::atomic::AtomicBool> {
    let fail_next_prepare = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let services = Arc::new(Stub::new(
        desktop_enabled,
        allow_browser_control,
        fail_next_prepare.clone(),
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
    fail_next_prepare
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
async fn console_setup_has_a_stable_contract_before_and_after_registration() {
    let s = Setup::with(VIEW_BIT);
    let auth = login(&s);
    for registered in [false, true] {
        if registered {
            register(&s);
        }
        let status = web(&s, "/api/workstations", None, Some(&auth)).await.json();
        assert_eq!(status["host_base_port"], 47989);
        assert_eq!(status["reserved_ports"], json!([3389]));
        assert_eq!(
            status["setup_state"],
            if registered { "ready" } else { "unconfigured" }
        );
        assert_eq!(
            status["provisioning"],
            json!({
                "enabled":false, "port":55421, "playback":false, "microphone":false,
                "presentation_default":"apps", "applications":[], "shared_folders":[]
            })
        );
        for key in [
            "wheel_input",
            "pen_input",
            "security_key",
            "clipboard_image",
            "files_download",
            "multi_app",
            "microphone",
            "desktop_presentation",
        ] {
            assert!(status["capabilities"][key].is_boolean(), "{key}");
        }
        assert_eq!(status["capabilities"]["pen_input"], registered);
        let checks = status["checks"].as_array().unwrap();
        assert_eq!(checks.len(), 9);
        let mut count = 0;
        for repair in checks.iter().filter_map(|row| row.get("repair")) {
            for field in ["id", "label", "summary"] {
                assert!(!repair[field].as_str().unwrap().is_empty());
            }
            for field in [
                "requires_elevation",
                "requires_restart",
                "requires_sign_out",
                "automated",
            ] {
                assert!(repair[field].is_boolean());
            }
            count += 1;
        }
        assert!(count > 0);
        let post = |body| web(&s, "/api/workstations", Some(body), Some(&auth));
        for id in [
            "verify_rdp_listener",
            "configure_virtual_audio",
            "configure_applications",
        ] {
            let guidance = post(json!({"action":"repair","repair_id":id})).await;
            assert_eq!(guidance.status, StatusCode::OK);
            assert_eq!(guidance.json()["repair"]["id"], id);
            assert_eq!(guidance.json()["repair"]["automated"], false);
        }
        assert_eq!(
            post(json!({"action":"repair","repair_id":"unrecognized"}))
                .await
                .status,
            StatusCode::BAD_REQUEST
        );
        assert!(
            post(json!({"action":"save_setup","provisioning":{"enabled":true,"port":0}}))
                .await
                .status
                .is_client_error()
        );
    }
}

#[tokio::test]
async fn setup_reports_effective_host_port_and_rejects_all_advertised_reservations() {
    use butterpollo_stream::state::Host;
    let directory = Fixture::profile();
    let f = Fixture {
        host: Host::load(directory.clone(), directory.join("assets"), Some(51234)).unwrap(),
    };
    let s = Setup {
        client: f.client(VIEW_BIT),
        connection: f.connection(true),
        f,
    };
    let auth = login(&s);
    {
        let mut config = s.host().config.write().unwrap();
        for (key, value) in [
            ("port", "50123"),
            ("enable_dsu_server", "true"),
            ("dsu_server_port", "31234"),
            ("webrtc_server", "true"),
            ("webrtc_port", "31235"),
            ("webrtc_media_port", "31236"),
        ] {
            config.values.insert(key.into(), value.into());
        }
    }
    let bind = "127.0.0.1".parse().unwrap();
    services::start(s.host(), bind, Arc::new(Peers::new(bind)));
    tokio::time::timeout(Duration::from_secs(10), async {
        while services::setup_state(s.host()).0 == "checking" {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let snapshot = web(&s, "/api/workstations", None, Some(&auth)).await.json();
    assert_eq!(snapshot["host_base_port"], 51234);
    assert_eq!(
        snapshot["reserved_ports"],
        json!([3389, 31234, 31235, 31236])
    );
    for port in [51229, 51255, 3389, 31234, 31235, 31236] {
        let response = web(
            &s,
            "/api/workstations",
            Some(json!({
                "action":"save_setup","provisioning":{"enabled":true,"port":port}
            })),
            Some(&auth),
        )
        .await;
        assert_eq!(response.status, StatusCode::BAD_REQUEST);
        assert!(response.text().contains("overlaps"), "{}", response.text());
    }
}

#[tokio::test]
async fn stale_concurrent_setup_saves_leave_persisted_policy_intact() {
    use butterpollo_session::workstation::setup;
    let s = Setup::with(VIEW_BIT);
    let auth = login(&s);
    let directory = &s.host().directory;
    let saved = setup::WorkstationProvisioning {
        port: 55435,
        ..Default::default()
    };
    setup::save_provisioning(directory, &saved).unwrap();
    // Only the disposable test profile is involved. No child is provisioned.
    if butterpollo_win_io::process::elevated().unwrap() {
        butterpollo_win_io::process::restrict_to_administrators(directory).unwrap();
    }
    let bind = "127.0.0.1".parse().unwrap();
    services::start(s.host(), bind, Arc::new(Peers::new(bind)));
    let wait = || async {
        tokio::time::timeout(Duration::from_secs(10), async {
            while services::setup_state(s.host()).0 == "checking" {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap()
    };
    wait().await;
    let get = || web(&s, "/api/workstations", None, Some(&auth));
    let post = |body| web(&s, "/api/workstations", Some(body), Some(&auth));
    let snapshot = get().await.json();
    let revision = snapshot["provisioning_revision"].as_u64().unwrap();
    let stale = json!({"action":"save_setup","expected_revision":revision+1,
        "provisioning":{"enabled":false,"port":55422}});
    let (a, b) = tokio::join!(post(stale.clone()), post(stale));
    for response in [a, b] {
        assert_eq!(response.status, StatusCode::CONFLICT);
        assert!(response.text().contains("Refresh Setup"));
    }
    let after = get().await.json();
    assert_eq!(after["provisioning"], snapshot["provisioning"]);
    assert_eq!(after["provisioning_revision"], revision);
    assert_eq!(setup::load_provisioning(directory).unwrap(), Some(saved));
    if butterpollo_win_io::process::elevated().unwrap() {
        assert_eq!(snapshot["provisioning"]["port"], 55435);
        let change = |port| {
            json!({"action":"save_setup","expected_revision":revision,
            "provisioning":{"enabled":false,"port":port}})
        };
        let (a, b) = tokio::join!(post(change(55436)), post(change(55437)));
        let winner = match (a.status, b.status) {
            (StatusCode::OK, StatusCode::CONFLICT) => 55436,
            (StatusCode::CONFLICT, StatusCode::OK) => 55437,
            _ => panic!("unexpected setup results {} / {}", a.text(), b.text()),
        };
        wait().await;
        assert_eq!(post(change(55438)).await.status, StatusCode::CONFLICT);
        assert_eq!(get().await.json()["provisioning_revision"], revision + 1);
        assert_eq!(
            setup::load_provisioning(directory).unwrap().unwrap().port,
            winner
        );
    }
}

#[tokio::test]
async fn console_reverification_retires_only_an_idle_registration_and_can_reinstall() {
    use butterpollo_stream::workstation::runtime::Management;
    let s = Setup::with(VIEW_BIT);
    let auth = login(&s);
    let bind = "127.0.0.1".parse().unwrap();
    services::start(s.host(), bind, Arc::new(Peers::new(bind)));
    // No policy in this disposable host. No Windows child or real account.
    let wait = || async {
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while services::setup_state(s.host()).0 == "checking" {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap()
    };
    wait().await;
    assert_eq!(services::setup_state(s.host()).0, "unconfigured");
    let post = |body| web(&s, "/api/workstations", Some(body), Some(&auth));
    let collision =
        post(json!({"action":"save_setup","provisioning":{"enabled":true,"port":3389}})).await;
    assert_eq!(collision.status, StatusCode::BAD_REQUEST);
    assert!(collision.text().contains("overlaps"));
    register(&s);
    let old = s.host().work_runtime.get().unwrap();
    // An idle listener may be finishing its maintenance tick.
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let response = post(json!({"action":"repair","repair_id":"revalidate_policy"})).await;
            if response.status == StatusCode::OK {
                break;
            }
            assert_eq!(response.status, StatusCode::BAD_REQUEST);
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    wait().await;
    assert!(s.host().work_runtime.get().is_none() && s.host().workspaces.get().is_none());
    register(&s);
    assert!(old.management(s.host(), Management::Status).is_err());
    let current = s.host().work_runtime.get().unwrap();
    assert!(!Arc::ptr_eq(&old, &current));
    assert!(current.management(s.host(), Management::Status).is_ok());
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
async fn browser_ignores_console_cookies_rejects_guest_tokens_and_replay_then_revokes_live_socket()
{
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
        web(&s, "/work/", None, Some(&auth)).await.text(),
        "Work only"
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
        web(&s, "/work/signal", None, Some(&auth)).await.status,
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
        web(&s, "/work/auth", Some(exchange(json!(""))), Some(&auth))
            .await
            .status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        attempt(exchange(json!("guest"))).await.status,
        StatusCode::FORBIDDEN
    );
    let reply = web(&s, "/work/auth", Some(exchange(code.clone())), Some(&auth)).await;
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
    let headers = format!(
        "Origin: https://test\r\nSec-WebSocket-Protocol: rubylight.work.v1\r\nCookie: {}\r\n",
        auth.0
    );
    let mut unauthorized = Ws::connect_with(addr, "/work/signal", &headers).await;
    unauthorized.send(json!({"version":2,"type":"work-authenticate","grant_token":auth.0,"role":"viewer","generation":t.generation})).await;
    unauthorized.closed().await;
    let mut ws = Ws::connect_with(addr, "/work/signal", &headers).await;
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
    let endpoint = s.host().workspaces.get().unwrap();
    let control = endpoint.local_control().unwrap();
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

#[tokio::test]
async fn switch_presentation_enforces_capability_viewer_consent_and_atomic_disconnect() {
    use butterpollo_webrtc::test_support::Ws;
    butterpollo_webrtc::sdp::testing::install_crypto();

    // 1. Without verified desktop capture, switching to desktop is cleanly refused.
    {
        let s = Setup::with(VIEW_BIT);
        let owner = start(&s).await;
        let status = call(&s, &s.connection, "GET", wire::STATUS_PATH, b"")
            .await
            .json();
        let rev = status["revision"].as_u64().unwrap();
        let refused = post_json(
            &s,
            &s.connection,
            wire::SESSION_PATH,
            session_body(
                &owner.attachment_token,
                2,
                owner.generation,
                rev,
                json!({"action":"switch_presentation","target":"desktop","disconnect_viewers":true}),
            ),
        )
        .await;
        assert_eq!(refused.status, StatusCode::OK, "{}", refused.text());
        assert_eq!(refused.json()["result"], "refused");
        assert_eq!(refused.json()["reason"], "not_permitted");
    }

    // 2. With verified desktop capture, mixed native + connected browser viewers,
    // pending grants/invitations, failure injection, same-target no-op, replay, and
    // atomic disconnect are all enforced end to end.
    let s = Setup::with(VIEW_BIT);
    let fail_next_prepare = register_stub_with(&s, true, false);
    let clients = std::slice::from_ref(&s.client);
    let snap = s.host().work_access.snapshot(clients).unwrap();
    s.host()
        .work_access
        .update(
            clients,
            host::access::Update::Grant {
                id: snap.devices[0].id.clone(),
                expected_revision: snap.revision,
                grant: host::access::Grant {
                    view: true,
                    control: true,
                    ..Default::default()
                },
            },
        )
        .unwrap();
    let start_reply = post_json(
        &s,
        &s.connection,
        wire::SESSION_PATH,
        session_body("", 1, 0, 0, json!({"action":"start"})),
    )
    .await;
    assert_eq!(start_reply.status, StatusCode::OK, "{}", start_reply.text());
    let owner: wire::AttachmentTicket =
        serde_json::from_value(start_reply.json()["ticket"].clone()).unwrap();
    assert_eq!(owner.scope, "apps");

    // Same-target no-op when already on Apps with an empty audience does not bump revision.
    let rev_before = call(&s, &s.connection, "GET", wire::STATUS_PATH, b"")
        .await
        .json()["revision"]
        .as_u64()
        .unwrap();
    let same_apps = post_json(
        &s,
        &s.connection,
        wire::SESSION_PATH,
        session_body(
            &owner.attachment_token,
            2,
            owner.generation,
            rev_before,
            json!({"action":"switch_presentation","target":"apps"}),
        ),
    )
    .await;
    assert_eq!(same_apps.status, StatusCode::OK);
    assert_eq!(same_apps.json()["ticket"]["scope"], "apps");
    assert_eq!(
        call(&s, &s.connection, "GET", wire::STATUS_PATH, b"")
            .await
            .json()["revision"]
            .as_u64()
            .unwrap(),
        rev_before
    );

    // Pair three additional devices: one joins as a live native viewer, two hold pending invitations
    // (one proves survival after failed prepare, one proves expiry after successful Desktop switch).
    let other = other_device(&s.f, VIEW_BIT, true);
    let make_device = |name: &str, uuid: &str| {
        let identity = Identity::generate().unwrap();
        let client = Client {
            name: name.into(),
            cert: identity.certificate.clone(),
            uuid: uuid.into(),
            perm: VIEW_BIT,
            enabled: true,
            extra: Default::default(),
        };
        s.f.host
            .paired
            .write()
            .unwrap()
            .add(&s.f.host.paired_path, client)
            .unwrap();
        Connection {
            certificate: Some(identity.der.clone()),
            ..s.f.connection(true)
        }
    };
    let third = make_device("Third device", "third-device");
    let fourth = make_device("Fourth device", "fourth-device");
    let (other_key, third_key, fourth_key) = {
        let roster = s.host().paired.read().unwrap();
        let mut keys = Vec::new();
        for name in ["Other device", "Third device", "Fourth device"] {
            let snapshot = s.host().work_access.snapshot(&roster.clients).unwrap();
            let id = snapshot
                .devices
                .iter()
                .find(|d| d.name == name)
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
            keys.push(id);
        }
        (keys[0].clone(), keys[1].clone(), keys[2].clone())
    };
    let invited = post_json(
        &s,
        &s.connection,
        wire::VIEWERS_PATH,
        request(&owner, 3, json!({"op":"invite","device":other_key})),
    )
    .await;
    assert_eq!(invited.status, StatusCode::OK, "{}", invited.text());
    let joined = post_json(
        &s,
        &other,
        wire::SESSION_PATH,
        session_body(
            "",
            1,
            owner.generation,
            invited.json()["revision"].as_u64().unwrap(),
            json!({"action":"watch"}),
        ),
    )
    .await;
    assert_eq!(joined.status, StatusCode::OK, "{}", joined.text());
    let viewer: wire::AttachmentTicket =
        serde_json::from_value(joined.json()["ticket"].clone()).unwrap();

    // Leave two paired devices with pending native invitations.
    assert_eq!(
        post_json(
            &s,
            &s.connection,
            wire::VIEWERS_PATH,
            request(&owner, 4, json!({"op":"invite","device":third_key})),
        )
        .await
        .status,
        StatusCode::OK
    );
    assert_eq!(
        post_json(
            &s,
            &s.connection,
            wire::VIEWERS_PATH,
            request(&owner, 5, json!({"op":"invite","device":fourth_key})),
        )
        .await
        .status,
        StatusCode::OK
    );

    // Issue three browser viewer grants: one connects over /work/signal, one proves survival
    // across a failed prepare, and one stays pending to prove expiry after Desktop commit.
    let live_browser_code = post_json(
        &s,
        &s.connection,
        wire::BROWSER_PATH,
        request(&owner, 6, json!({"op":"issue","seconds":60})),
    )
    .await
    .json()["issued"]["token"]
        .clone();
    let survived_browser_code = post_json(
        &s,
        &s.connection,
        wire::BROWSER_PATH,
        request(&owner, 7, json!({"op":"issue","seconds":60})),
    )
    .await
    .json()["issued"]["token"]
        .clone();
    let pending_browser_code = post_json(
        &s,
        &s.connection,
        wire::BROWSER_PATH,
        request(&owner, 8, json!({"op":"issue","seconds":60})),
    )
    .await
    .json()["issued"]["token"]
        .clone();
    let exchanged = web(
        &s,
        "/work/auth",
        Some(json!({"code":live_browser_code,"device_name":"Browser viewer","requested_role":"viewer"})),
        None,
    )
    .await;
    assert_eq!(exchanged.status, StatusCode::OK, "{}", exchanged.text());
    let browser_grant_token = exchanged.json()["grant_token"].clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router =
        butterpollo_web::web::guest_router(s.host().clone()).layer(Extension(s.connection.clone()));
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let headers = "Origin: https://test\r\nSec-WebSocket-Protocol: rubylight.work.v1\r\n";
    let mut ws = Ws::connect_with(addr, "/work/signal", headers).await;
    ws.send(json!({"version":2,"type":"work-authenticate","grant_token":browser_grant_token,"role":"viewer","generation":owner.generation})).await;
    ws.expect("work-authenticated").await;

    // Both GET /workstation/status and POST /workstation/viewers expose the complete
    // mixed audience (native viewer + connected browser viewer) with discoverable visit IDs.
    let status = call(&s, &s.connection, "GET", wire::STATUS_PATH, b"")
        .await
        .json();
    assert_eq!(status["viewers"].as_array().unwrap().len(), 2);
    let list = post_json(
        &s,
        &s.connection,
        wire::VIEWERS_PATH,
        request(&owner, 9, json!({"op":"list"})),
    )
    .await
    .json();
    let entries = list["viewers"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    let native_visit = entries
        .iter()
        .find(|v| v["device"] != "Browser viewer")
        .unwrap()["visit"]
        .as_u64()
        .unwrap();
    let browser_visit = entries
        .iter()
        .find(|v| v["device"] == "Browser viewer")
        .unwrap()["visit"]
        .as_u64()
        .unwrap();
    let rev = list["revision"].as_u64().unwrap();

    // Switching to desktop with no decision is refused cleanly.
    let unconfirmed = post_json(
        &s,
        &s.connection,
        wire::SESSION_PATH,
        session_body(
            &owner.attachment_token,
            10,
            owner.generation,
            rev,
            json!({"action":"switch_presentation","target":"desktop"}),
        ),
    )
    .await;
    assert_eq!(unconfirmed.status, StatusCode::OK);
    assert_eq!(unconfirmed.json()["result"], "refused");
    assert_eq!(unconfirmed.json()["reason"], "confirm_required");

    // Reauthorizing only the native viewer (omitting the connected browser viewer) is refused.
    let partial = post_json(
        &s,
        &s.connection,
        wire::SESSION_PATH,
        session_body(
            &owner.attachment_token,
            11,
            owner.generation,
            rev,
            json!({"action":"switch_presentation","target":"desktop","reauthorize_viewers":[native_visit]}),
        ),
    )
    .await;
    assert_eq!(partial.status, StatusCode::OK);
    assert_eq!(partial.json()["result"], "refused");
    assert_eq!(partial.json()["reason"], "revision_conflict");

    // Failure injection during prepare_presentation with disconnect_viewers: true must fail
    // transactionally: revision, Apps scope, both live visit IDs, pending browser grants,
    // and pending native invitations all remain intact!
    fail_next_prepare.store(true, Ordering::Release);
    post_json(
        &s,
        &s.connection,
        wire::SESSION_PATH,
        session_body(
            &owner.attachment_token,
            12,
            owner.generation,
            rev,
            json!({"action":"switch_presentation","target":"desktop","disconnect_viewers":true}),
        ),
    )
    .await
    .assert_error(503, "temporarily_unavailable");
    // Revision is unchanged and live presentation is still Apps (no-op Apps switch preserves revision).
    let apps_check = post_json(
        &s,
        &s.connection,
        wire::SESSION_PATH,
        session_body(
            &owner.attachment_token,
            13,
            owner.generation,
            rev,
            json!({"action":"switch_presentation","target":"apps"}),
        ),
    )
    .await;
    assert_eq!(apps_check.status, StatusCode::OK, "{}", apps_check.text());
    assert_eq!(apps_check.json()["ticket"]["scope"], "apps");
    let after_fail = post_json(
        &s,
        &s.connection,
        wire::VIEWERS_PATH,
        request(&owner, 14, json!({"op":"list"})),
    )
    .await
    .json();
    assert_eq!(after_fail["revision"].as_u64().unwrap(), rev);
    let after_fail_visits: std::collections::BTreeSet<u64> = after_fail["viewers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["visit"].as_u64().unwrap())
        .collect();
    assert_eq!(
        after_fail_visits,
        std::collections::BTreeSet::from([native_visit, browser_visit])
    );
    assert_eq!(
        post_json(
            &s,
            &other,
            wire::APPS_PATH,
            request(&viewer, 2, json!({"op":"list"})),
        )
        .await
        .status,
        StatusCode::OK
    );
    // Prove pending browser grants survived the failure (exchanging without connecting keeps audience = 2).
    assert_eq!(
        web(
            &s,
            "/work/auth",
            Some(json!({"code":survived_browser_code,"device_name":"Survived tab","requested_role":"viewer"})),
            None,
        )
        .await
        .status,
        StatusCode::OK
    );
    // Prove pending native invitations survived the failure (`fourth` joins cleanly, then is removed).
    let fourth_joined = post_json(
        &s,
        &fourth,
        wire::SESSION_PATH,
        session_body("", 1, owner.generation, rev, json!({"action":"watch"})),
    )
    .await;
    assert_eq!(
        fourth_joined.status,
        StatusCode::OK,
        "{}",
        fourth_joined.text()
    );
    let with_fourth = post_json(
        &s,
        &s.connection,
        wire::VIEWERS_PATH,
        request(&owner, 15, json!({"op":"list"})),
    )
    .await
    .json();
    let fourth_visit = with_fourth["viewers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["device"] == "Fourth device")
        .unwrap()["visit"]
        .as_u64()
        .unwrap();
    let removed_fourth = post_json(
        &s,
        &s.connection,
        wire::VIEWERS_PATH,
        request(&owner, 16, json!({"op":"remove","viewer":fourth_visit})),
    )
    .await
    .json();

    // Reauthorizing the complete mixed audience succeeds, keeps both connected viewers alive,
    // and expires the pending unredeemed browser grant and pending native invitation.
    let rev = removed_fourth["revision"].as_u64().unwrap();
    let reauth_body = session_body(
        &owner.attachment_token,
        17,
        owner.generation,
        rev,
        json!({"action":"switch_presentation","target":"desktop","reauthorize_viewers":[native_visit, browser_visit]}),
    );
    let reauth = post_json(&s, &s.connection, wire::SESSION_PATH, reauth_body.clone()).await;
    assert_eq!(reauth.status, StatusCode::OK, "{}", reauth.text());
    assert_eq!(reauth.json()["result"], "ticket");
    assert_eq!(reauth.json()["ticket"]["scope"], "desktop");
    assert_eq!(
        post_json(&s, &s.connection, wire::SESSION_PATH, reauth_body.clone())
            .await
            .json(),
        reauth.json()
    );
    // Pending unredeemed browser code and pending native invitation were invalidated.
    assert_eq!(
        web(
            &s,
            "/work/auth",
            Some(json!({"code":pending_browser_code,"device_name":"Late tab","requested_role":"viewer"})),
            None,
        )
        .await
        .status,
        StatusCode::FORBIDDEN
    );
    let desktop_rev = call(&s, &s.connection, "GET", wire::STATUS_PATH, b"")
        .await
        .json()["revision"]
        .as_u64()
        .unwrap();
    post_json(
        &s,
        &third,
        wire::SESSION_PATH,
        session_body(
            "",
            1,
            owner.generation,
            desktop_rev,
            json!({"action":"watch"}),
        ),
    )
    .await
    .assert_error(403, "permission_required");
    // Both exact reauthorized visit IDs (native + connected browser) remain active!
    let list_after_reauth = post_json(
        &s,
        &s.connection,
        wire::VIEWERS_PATH,
        request(&owner, 18, json!({"op":"list"})),
    )
    .await
    .json();
    let reauth_visits: std::collections::BTreeSet<u64> = list_after_reauth["viewers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["visit"].as_u64().unwrap())
        .collect();
    assert_eq!(
        reauth_visits,
        std::collections::BTreeSet::from([native_visit, browser_visit])
    );
    assert_eq!(
        post_json(
            &s,
            &other,
            wire::APPS_PATH,
            request(&viewer, 3, json!({"op":"list"})),
        )
        .await
        .status,
        StatusCode::OK
    );

    // Same-target no-op while already on Desktop with populated audience does NOT demand
    // fresh consent, disconnect viewers, or increment the revision.
    let same_desktop = post_json(
        &s,
        &s.connection,
        wire::SESSION_PATH,
        session_body(
            &owner.attachment_token,
            19,
            owner.generation,
            desktop_rev,
            json!({"action":"switch_presentation","target":"desktop"}),
        ),
    )
    .await;
    assert_eq!(same_desktop.status, StatusCode::OK);
    assert_eq!(same_desktop.json()["ticket"]["scope"], "desktop");
    assert_eq!(
        call(&s, &s.connection, "GET", wire::STATUS_PATH, b"")
            .await
            .json()["revision"]
            .as_u64()
            .unwrap(),
        desktop_rev
    );

    // Switch back to Apps, then verify replaying the earlier desktop request_id returns
    // its cached historical receipt without mutating the current Apps presentation.
    let back_to_apps = post_json(
        &s,
        &s.connection,
        wire::SESSION_PATH,
        session_body(
            &owner.attachment_token,
            20,
            owner.generation,
            desktop_rev,
            json!({"action":"switch_presentation","target":"apps"}),
        ),
    )
    .await;
    assert_eq!(
        back_to_apps.status,
        StatusCode::OK,
        "{}",
        back_to_apps.text()
    );
    assert_eq!(back_to_apps.json()["ticket"]["scope"], "apps");
    let apps_rev = call(&s, &s.connection, "GET", wire::STATUS_PATH, b"")
        .await
        .json()["revision"]
        .as_u64()
        .unwrap();
    let replayed = post_json(&s, &s.connection, wire::SESSION_PATH, reauth_body).await;
    assert_eq!(replayed.json(), reauth.json());
    assert_eq!(
        call(&s, &s.connection, "GET", wire::STATUS_PATH, b"")
            .await
            .json()["revision"]
            .as_u64()
            .unwrap(),
        apps_rev
    );

    // Switching to Desktop with disconnect_viewers: true atomically disconnects BOTH
    // the native viewer and the connected browser viewer.
    let disconnected = post_json(
        &s,
        &s.connection,
        wire::SESSION_PATH,
        session_body(
            &owner.attachment_token,
            21,
            owner.generation,
            apps_rev,
            json!({"action":"switch_presentation","target":"desktop","disconnect_viewers":true}),
        ),
    )
    .await;
    assert_eq!(
        disconnected.status,
        StatusCode::OK,
        "{}",
        disconnected.text()
    );
    assert_eq!(disconnected.json()["ticket"]["scope"], "desktop");
    let list_after = post_json(
        &s,
        &s.connection,
        wire::VIEWERS_PATH,
        request(&owner, 22, json!({"op":"list"})),
    )
    .await
    .json();
    assert_eq!(list_after["viewers"], json!([]));
    post_json(
        &s,
        &other,
        wire::APPS_PATH,
        request(&viewer, 4, json!({"op":"list"})),
    )
    .await
    .assert_error(409, "not_session_owner");
    while let Some(msg) = ws.next().await {
        assert_eq!(msg["type"], "audience-updated");
    }
    server.abort();
}

#[tokio::test]
async fn browser_desktop_switch_clears_pending_native_invitations() {
    use butterpollo_webrtc::test_support::Ws;
    butterpollo_webrtc::sdp::testing::install_crypto();
    let s = Setup::with(VIEW_BIT);
    let _fail = register_stub_with(&s, true, true);
    let clients = std::slice::from_ref(&s.client);
    let snap = s.host().work_access.snapshot(clients).unwrap();
    s.host()
        .work_access
        .update(
            clients,
            host::access::Update::Grant {
                id: snap.devices[0].id.clone(),
                expected_revision: snap.revision,
                grant: host::access::Grant {
                    view: true,
                    control: true,
                    ..Default::default()
                },
            },
        )
        .unwrap();
    let owner: wire::AttachmentTicket = serde_json::from_value(
        post_json(
            &s,
            &s.connection,
            wire::SESSION_PATH,
            session_body("", 1, 0, 0, json!({"action":"start"})),
        )
        .await
        .json()["ticket"]
            .clone(),
    )
    .unwrap();

    // Invite a paired viewer (leaving a pending native invitation).
    let other = other_device(&s.f, VIEW_BIT, true);
    let other_key = {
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
    assert_eq!(
        post_json(
            &s,
            &s.connection,
            wire::VIEWERS_PATH,
            request(&owner, 2, json!({"op":"invite","device":other_key})),
        )
        .await
        .status,
        StatusCode::OK
    );

    // Delegate control to a browser controller and switch to Desktop from /work/signal.
    let code = post_json(
        &s,
        &s.connection,
        wire::BROWSER_PATH,
        request(&owner, 3, json!({"op":"issue","seconds":60})),
    )
    .await
    .json()["issued"]["token"]
        .clone();
    let exchanged = web(
        &s,
        "/work/auth",
        Some(json!({"code":code,"device_name":"Browser ctrl","requested_role":"controller"})),
        None,
    )
    .await;
    assert_eq!(exchanged.status, StatusCode::OK, "{}", exchanged.text());
    let grant_token = exchanged.json()["grant_token"].clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router =
        butterpollo_web::web::guest_router(s.host().clone()).layer(Extension(s.connection.clone()));
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let headers = "Origin: https://test\r\nSec-WebSocket-Protocol: rubylight.work.v1\r\n";
    let mut ws = Ws::connect_with(addr, "/work/signal", headers).await;
    ws.send(json!({"version":2,"type":"work-authenticate","grant_token":grant_token,"role":"controller","generation":owner.generation})).await;
    ws.expect("work-authenticated").await;
    ws.send(json!({"version":2,"type":"work-switch-presentation","generation":owner.generation,"presentation_id":"desktop","disconnect_viewers":true})).await;
    let changed = loop {
        let msg = ws.next().await.unwrap();
        if msg["type"] == "presentation-changed" {
            break msg;
        }
    };
    assert_eq!(changed["presentation_id"], "desktop");

    // The pending native invitation issued under Apps must have been cleared.
    let rev = call(&s, &other, "GET", wire::STATUS_PATH, b"").await.json()["revision"]
        .as_u64()
        .unwrap();
    post_json(
        &s,
        &other,
        wire::SESSION_PATH,
        session_body("", 1, owner.generation, rev, json!({"action":"watch"})),
    )
    .await
    .assert_error(403, "permission_required");
    server.abort();
}
