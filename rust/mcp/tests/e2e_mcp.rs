//! End-to-end tests for `rubylight-mcp` over real stdio JSON-RPC and hardened
//! loopback Streamable HTTP backed by an in-process `AgentGuard` IPC bridge.

// Unix domain socket test harness used on Linux/macOS CI and local Tier 0 runs.
#[cfg(unix)]
mod unix_e2e {
    use std::path::PathBuf;
    use std::process::Stdio;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
    use rubylight_mcp::{
        DEFAULT_MAX_HTTP_BODY_BYTES, HttpServerConfig, IpcTargetMode, McpIpcClient,
        build_http_router, validate_loopback_addr,
    };
    use rubylight_native_api::mcp_ipc::{
        AgentControlAction, AgentGuard, AgentGuardConfig, AgentState, DEFAULT_PANIC_HOTKEY,
        DevLogEntry, DisplayGeometry, FrameCaptureResult, HeldRelease, McpErrorCode, McpIpcRequest,
        McpIpcResponse, McpOp, McpResult, McpTarget, MouseActionKind, SessionStatusResult,
        TelemetrySnapshot, WatchdogReport, redact_clipboard_summary,
    };
    use serde_json::{Value, json};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::net::{TcpListener, TcpStream, UnixListener};
    use tokio::process::{Child, ChildStdin, ChildStdout, Command};
    use tokio::sync::Mutex;
    use tokio_util::sync::CancellationToken;

    const COMPUTER_USE_TOOLS: &[&str] = &[
        "agent_control",
        "clipboard_get",
        "clipboard_set",
        "keyboard_hotkey",
        "keyboard_type",
        "mouse_action",
        "screen_capture",
        "session_status",
        "wait_for_visual_change",
    ];

    const DEV_TOOLS: &[&str] = &[
        "dev_config",
        "dev_fault_inject",
        "dev_logs",
        "dev_process",
        "dev_telemetry",
        "dev_watchdogs",
    ];

    struct BridgeState {
        guard: AgentGuard,
        clipboard: String,
        frame_seq: u64,
        mutate_on_second_frame: bool,
        last_mouse: Option<(f64, f64)>,
        last_hotkey: Option<Vec<String>>,
        released_events: Vec<HeldRelease>,
        disconnect_count: u64,
        active_config: Value,
        faults_injected: Vec<String>,
        start: Instant,
    }

    impl BridgeState {
        fn new(guard_cfg: AgentGuardConfig) -> Self {
            Self {
                guard: AgentGuard::new(guard_cfg),
                clipboard: "initial-clipboard".to_owned(),
                frame_seq: 0,
                mutate_on_second_frame: false,
                last_mouse: None,
                last_hotkey: None,
                released_events: Vec::new(),
                disconnect_count: 0,
                active_config: json!({ "profile": "workstation", "fps": 120 }),
                faults_injected: Vec::new(),
                start: Instant::now(),
            }
        }

        fn now_ms(&self) -> u64 {
            self.start.elapsed().as_millis() as u64
        }

        fn geometry() -> DisplayGeometry {
            DisplayGeometry {
                stream_width: 64,
                stream_height: 36,
                logical_width: 32,
                logical_height: 18,
                dpi_scale: 2.0,
                display_id: Some("spectator-1".to_owned()),
                spectator_isolated: true,
            }
        }

        fn render_frame(&mut self) -> FrameCaptureResult {
            self.frame_seq += 1;
            let w = 64u32;
            let h = 36u32;
            let mut rgba = vec![0u8; (w * h * 4) as usize];
            let flipped = self.mutate_on_second_frame && self.frame_seq >= 2;
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    if flipped && x < 32 && y < 18 {
                        rgba[i] = 250;
                        rgba[i + 1] = 20;
                        rgba[i + 2] = 20;
                        rgba[i + 3] = 255;
                    } else {
                        rgba[i] = 30;
                        rgba[i + 1] = 60;
                        rgba[i + 2] = 180;
                        rgba[i + 3] = 255;
                    }
                }
            }
            let hash = if flipped { 2 } else { 1 };
            FrameCaptureResult {
                width: w,
                height: h,
                rgba_base64: Some(BASE64_STANDARD.encode(&rgba)),
                encoded_base64: None,
                format: None,
                geometry: Self::geometry(),
                seq: self.frame_seq,
                frame_hash: hash,
            }
        }
    }

    struct MockBridge {
        socket_path: PathBuf,
        _dir: tempfile::TempDir,
        state: Arc<Mutex<BridgeState>>,
        shutdown: Arc<AtomicBool>,
        ct: CancellationToken,
        active_conns: Arc<AtomicU64>,
    }

    impl MockBridge {
        async fn start(guard_cfg: AgentGuardConfig) -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let socket_path = dir.path().join("mock-mcp.sock");
            let listener = UnixListener::bind(&socket_path).expect("bind unix socket");
            let state = Arc::new(Mutex::new(BridgeState::new(guard_cfg)));
            let shutdown = Arc::new(AtomicBool::new(false));
            let ct = CancellationToken::new();
            let active_conns = Arc::new(AtomicU64::new(0));

            let accept_state = Arc::clone(&state);
            let accept_ct = ct.clone();
            let accept_conns = Arc::clone(&active_conns);

            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = accept_ct.cancelled() => break,
                        accepted = listener.accept() => {
                            let Ok((stream, _)) = accepted else {
                                break;
                            };
                            let st = Arc::clone(&accept_state);
                            let conns = Arc::clone(&accept_conns);
                            conns.fetch_add(1, Ordering::SeqCst);
                            tokio::spawn(async move {
                                handle_ipc_conn(stream, st).await;
                                conns.fetch_sub(1, Ordering::SeqCst);
                            });
                        }
                    }
                }
            });

            Self {
                socket_path,
                _dir: dir,
                state,
                shutdown,
                ct,
                active_conns,
            }
        }
    }

    impl Drop for MockBridge {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::SeqCst);
            self.ct.cancel();
        }
    }

    async fn handle_ipc_conn(stream: tokio::net::UnixStream, state: Arc<Mutex<BridgeState>>) {
        let (read_half, mut write_half) = stream.into_split();
        let mut reader = BufReader::new(read_half);
        let mut line = String::new();

        loop {
            line.clear();
            match reader.read_line(&mut line).await {
                Ok(0) | Err(_) => {
                    let mut st = state.lock().await;
                    let now = st.now_ms();
                    let released = st.guard.on_client_disconnect(now);
                    if !released.is_empty() {
                        st.released_events.push(released);
                    }
                    st.disconnect_count += 1;
                    break;
                }
                Ok(_) => {}
            }

            let req: McpIpcRequest = match serde_json::from_str(line.trim()) {
                Ok(r) => r,
                Err(err) => {
                    let resp = McpIpcResponse::err(0, McpErrorCode::Invalid, err.to_string());
                    let _ = write_json_line(&mut write_half, &resp).await;
                    continue;
                }
            };

            let resp = dispatch_op(&state, req).await;
            if write_json_line(&mut write_half, &resp).await.is_err() {
                let mut st = state.lock().await;
                let now = st.now_ms();
                let released = st.guard.on_client_disconnect(now);
                if !released.is_empty() {
                    st.released_events.push(released);
                }
                st.disconnect_count += 1;
                break;
            }
        }
    }

    async fn write_json_line(
        writer: &mut tokio::net::unix::OwnedWriteHalf,
        resp: &McpIpcResponse,
    ) -> std::io::Result<()> {
        let mut bytes = serde_json::to_vec(resp).expect("serialize response");
        bytes.push(b'\n');
        writer.write_all(&bytes).await?;
        writer.flush().await
    }

    async fn dispatch_op(state: &Arc<Mutex<BridgeState>>, req: McpIpcRequest) -> McpIpcResponse {
        let mut st = state.lock().await;
        let now = st.now_ms();
        let id = req.id;

        match req.op {
            McpOp::SessionStatus => {
                let agent_state = st.guard.state(now);
                let status = SessionStatusResult {
                    target: McpTarget::Nightjar,
                    streaming: true,
                    mode: "work".to_owned(),
                    active_app: Some("Desktop".to_owned()),
                    geometry: BridgeState::geometry(),
                    agent_state,
                    human_override_active: agent_state == AgentState::HumanPaused,
                    cooldown_remaining_ms: st.guard.cooldown_remaining_ms(now),
                    takeover_hotkey: DEFAULT_PANIC_HOTKEY.to_owned(),
                    held_keys: st.guard.held_keys_count(),
                    held_buttons: st.guard.held_buttons_count(),
                    audit_count: st.guard.audit_len(),
                };
                McpIpcResponse::ok(id, McpResult::SessionStatus(status))
            }
            McpOp::ScreenCapture { .. } => {
                let frame = st.render_frame();
                McpIpcResponse::ok(id, McpResult::ScreenCapture(frame))
            }
            McpOp::MouseAction(m) => {
                let summary = format!("{:?}", m.kind);
                if let Err(err) = st.guard.authorize_action(now, "mouse_action", &summary) {
                    return McpIpcResponse::err(id, err.code, err.message);
                }
                if let (Some(x), Some(y)) = (m.x, m.y) {
                    st.last_mouse = Some((x, y));
                }
                if matches!(m.kind, MouseActionKind::Down)
                    && let Some(btn) = m.button
                {
                    st.guard.note_button_down(btn, now);
                } else if matches!(m.kind, MouseActionKind::Up)
                    && let Some(btn) = m.button
                {
                    st.guard.note_button_up(btn, now);
                }
                McpIpcResponse::ok(id, McpResult::Ack { detail: None })
            }
            McpOp::KeyboardType { text } => {
                if let Err(err) = st.guard.authorize_action(
                    now,
                    "keyboard_type",
                    &format!("{} chars", text.len()),
                ) {
                    return McpIpcResponse::err(id, err.code, err.message);
                }
                McpIpcResponse::ok(id, McpResult::Ack { detail: None })
            }
            McpOp::KeyboardHotkey { keys } => {
                let summary = keys.join("+");
                if let Err(err) = st.guard.authorize_action(now, "keyboard_hotkey", &summary) {
                    return McpIpcResponse::err(id, err.code, err.message);
                }
                for k in &keys {
                    st.guard.note_key_down(k.clone(), now);
                }
                st.last_hotkey = Some(keys.clone());
                for k in &keys {
                    st.guard.note_key_up(k, now);
                }
                McpIpcResponse::ok(
                    id,
                    McpResult::Ack {
                        detail: Some(summary),
                    },
                )
            }
            McpOp::ClipboardGet => {
                let red = redact_clipboard_summary(st.clipboard.len());
                if let Err(err) = st.guard.authorize_action(now, "clipboard_get", &red) {
                    return McpIpcResponse::err(id, err.code, err.message);
                }
                let text = st.clipboard.clone();
                McpIpcResponse::ok(id, McpResult::Clipboard { text })
            }
            McpOp::ClipboardSet { text } => {
                if let Err(err) = st.guard.authorize_action(now, "clipboard_set", &text) {
                    return McpIpcResponse::err(id, err.code, err.message);
                }
                st.clipboard = text;
                McpIpcResponse::ok(id, McpResult::Ack { detail: None })
            }
            McpOp::AgentControl {
                action,
                reason,
                limit,
            } => match action {
                AgentControlAction::RequestControl => {
                    match st.guard.request_control(now, reason.as_deref()) {
                        Ok(state) => McpIpcResponse::ok(
                            id,
                            McpResult::AgentControl {
                                state,
                                hud: Some(st.guard.hud_snapshot(now)),
                                audit: None,
                                spectator_display_id: Some("spectator-1".to_owned()),
                                detail: None,
                            },
                        ),
                        Err(err) => McpIpcResponse::err(id, err.code, err.message),
                    }
                }
                AgentControlAction::ReleaseControl => {
                    let released = st.guard.release_control(now);
                    if !released.is_empty() {
                        st.released_events.push(released);
                    }
                    McpIpcResponse::ok(
                        id,
                        McpResult::AgentControl {
                            state: st.guard.state(now),
                            hud: Some(st.guard.hud_snapshot(now)),
                            audit: None,
                            spectator_display_id: None,
                            detail: None,
                        },
                    )
                }
                AgentControlAction::SelectSpectatorDisplay => McpIpcResponse::ok(
                    id,
                    McpResult::AgentControl {
                        state: st.guard.state(now),
                        hud: None,
                        audit: None,
                        spectator_display_id: Some("spectator-1".to_owned()),
                        detail: Some("isolated spectator display selected".to_owned()),
                    },
                ),
                AgentControlAction::PauseForHuman => {
                    if let Some(released) = st.guard.note_human_input(now)
                        && !released.is_empty()
                    {
                        st.released_events.push(released);
                    }
                    McpIpcResponse::ok(
                        id,
                        McpResult::AgentControl {
                            state: st.guard.state(now),
                            hud: Some(st.guard.hud_snapshot(now)),
                            audit: None,
                            spectator_display_id: None,
                            detail: None,
                        },
                    )
                }
                AgentControlAction::Status => McpIpcResponse::ok(
                    id,
                    McpResult::AgentControl {
                        state: st.guard.state(now),
                        hud: Some(st.guard.hud_snapshot(now)),
                        audit: None,
                        spectator_display_id: Some("spectator-1".to_owned()),
                        detail: None,
                    },
                ),
                AgentControlAction::AuditTail => {
                    let entries = st.guard.audit_tail(limit.unwrap_or(64));
                    McpIpcResponse::ok(
                        id,
                        McpResult::AgentControl {
                            state: st.guard.state(now),
                            hud: None,
                            audit: Some(entries),
                            spectator_display_id: None,
                            detail: None,
                        },
                    )
                }
                _ => McpIpcResponse::err(id, McpErrorCode::Unsupported, "human-only action"),
            },
            McpOp::DevTelemetry => McpIpcResponse::ok(
                id,
                McpResult::DevTelemetry(TelemetrySnapshot {
                    frames: 500,
                    packets: 2500,
                    bytes: 1_234_567,
                    idr_requests: 2,
                    frames_lost_on_send: 0,
                    frames_replaced: 1,
                    fps: 120.0,
                    capture_ms: 1.0,
                    encode_ms: 2.0,
                    network_ms: 0.7,
                    decode_ms: 1.2,
                    present_ms: 0.5,
                    pacing_variance_ms: 0.1,
                    jitter_buffer_ms: 1.5,
                    packet_loss_pct: 0.0,
                    bitrate_kbps: 50_000,
                    codec: "hevc".to_owned(),
                    chroma_444: true,
                    hdr: false,
                    mcp_idle_overhead_us: 9,
                }),
            ),
            McpOp::DevLogs { limit, .. } => {
                let mut entries = vec![DevLogEntry {
                    timestamp_ms: now,
                    level: "INFO".to_owned(),
                    target: "nightjar::session".to_owned(),
                    message: "stream active".to_owned(),
                }];
                if let Some(n) = limit {
                    entries.truncate(n);
                }
                McpIpcResponse::ok(id, McpResult::DevLogs { entries })
            }
            McpOp::DevConfig {
                action,
                key,
                value_json,
                profile,
            } => {
                if let (Some(k), Some(v)) = (key, value_json)
                    && let Ok(parsed) = serde_json::from_str::<Value>(&v)
                {
                    st.active_config[k] = parsed;
                }
                if let Some(p) = profile {
                    st.active_config["profile"] = Value::String(p);
                }
                McpIpcResponse::ok(
                    id,
                    McpResult::DevConfig {
                        json: Some(st.active_config.to_string()),
                        applied: Some(true),
                        detail: Some(format!("{action:?}")),
                    },
                )
            }
            McpOp::DevFaultInject { kind, .. } => {
                st.faults_injected.push(format!("{kind:?}"));
                McpIpcResponse::ok(
                    id,
                    McpResult::DevFaultInject {
                        applied: true,
                        detail: Some(format!("injected {kind:?}")),
                    },
                )
            }
            McpOp::DevWatchdogs => McpIpcResponse::ok(
                id,
                McpResult::DevWatchdogs(WatchdogReport {
                    virtual_display_active: true,
                    virtual_display_orphaned: false,
                    audio_route_active: true,
                    audio_restored_cleanly: true,
                    held_keys_count: st.guard.held_keys_count(),
                    held_buttons_count: st.guard.held_buttons_count(),
                    agent_watchdog_ok: true,
                }),
            ),
        }
    }

    struct StdioClient {
        child: Child,
        stdin: ChildStdin,
        stdout: BufReader<ChildStdout>,
        next_id: u64,
    }

    impl StdioClient {
        async fn spawn(socket_path: &PathBuf, dev: bool) -> Self {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_rubylight-mcp"));
            cmd.arg("--socket")
                .arg(socket_path)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            if dev {
                cmd.arg("--dev");
            }
            let mut child = cmd.spawn().expect("spawn rubylight-mcp");
            let stdin = child.stdin.take().expect("stdin");
            let stdout = BufReader::new(child.stdout.take().expect("stdout"));
            let mut client = Self {
                child,
                stdin,
                stdout,
                next_id: 1,
            };

            let init = client
                .request(
                    "initialize",
                    json!({
                        "protocolVersion": "2025-03-26",
                        "capabilities": {},
                        "clientInfo": { "name": "e2e-test", "version": "1.0" }
                    }),
                )
                .await;
            assert!(init.get("result").is_some(), "initialize failed: {init}");
            client.notify("notifications/initialized", json!({})).await;
            client
        }

        async fn notify(&mut self, method: &str, params: Value) {
            let msg = json!({
                "jsonrpc": "2.0",
                "method": method,
                "params": params,
            });
            let mut line = serde_json::to_vec(&msg).expect("serialize notify");
            line.push(b'\n');
            self.stdin.write_all(&line).await.expect("write notify");
            self.stdin.flush().await.expect("flush notify");
        }

        async fn request(&mut self, method: &str, params: Value) -> Value {
            let id = self.next_id;
            self.next_id += 1;
            let msg = json!({
                "jsonrpc": "2.0",
                "id": id,
                "method": method,
                "params": params,
            });
            let mut line = serde_json::to_vec(&msg).expect("serialize request");
            line.push(b'\n');
            self.stdin.write_all(&line).await.expect("write request");
            self.stdin.flush().await.expect("flush request");

            let mut resp_line = String::new();
            let n = tokio::time::timeout(
                Duration::from_secs(10),
                self.stdout.read_line(&mut resp_line),
            )
            .await
            .expect("stdio response timeout")
            .expect("read stdio response");
            assert!(n > 0, "rubylight-mcp closed stdout unexpectedly");
            serde_json::from_str(&resp_line).expect("parse JSON-RPC response")
        }

        async fn list_tools(&mut self) -> Vec<String> {
            let resp = self.request("tools/list", json!({})).await;
            let mut names: Vec<String> = resp["result"]["tools"]
                .as_array()
                .expect("tools array")
                .iter()
                .map(|t| t["name"].as_str().expect("tool name").to_owned())
                .collect();
            names.sort();
            names
        }

        async fn call_tool(&mut self, name: &str, args: Value) -> Value {
            let resp = self
                .request("tools/call", json!({ "name": name, "arguments": args }))
                .await;
            assert!(resp.get("result").is_some(), "tool call error: {resp}");
            resp["result"].clone()
        }

        async fn close(mut self) {
            drop(self.stdin);
            let _ = tokio::time::timeout(Duration::from_secs(3), self.child.wait()).await;
        }
    }

    fn text_json(result: &Value) -> Value {
        assert_ne!(
            result["isError"], true,
            "expected success tool result, got error: {result}"
        );
        let content = result["content"].as_array().expect("content array");
        let text = content
            .iter()
            .find(|c| c["type"] == "text")
            .and_then(|c| c["text"].as_str())
            .expect("text content block");
        serde_json::from_str(text).expect("tool JSON text")
    }

    async fn raw_http_request(
        addr: std::net::SocketAddr,
        host: &str,
        origin: Option<&str>,
        auth: Option<&str>,
        body: &[u8],
    ) -> (u16, String) {
        let mut stream = TcpStream::connect(addr).await.expect("tcp connect");
        let mut req = format!(
            "POST /mcp HTTP/1.1\r\nHost: {host}\r\nAccept: application/json, text/event-stream\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
            body.len()
        );
        if let Some(o) = origin {
            req.push_str(&format!("Origin: {o}\r\n"));
        }
        if let Some(a) = auth {
            req.push_str(&format!("Authorization: {a}\r\n"));
        }
        req.push_str("\r\n");
        stream.write_all(req.as_bytes()).await.expect("write head");
        stream.write_all(body).await.expect("write body");
        stream.flush().await.expect("flush");

        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.expect("read response");
        let text = String::from_utf8_lossy(&raw).into_owned();
        let status = text
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .expect("HTTP status code");
        let body_str = text
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_owned())
            .unwrap_or_default();
        (status, body_str)
    }

    #[tokio::test]
    async fn stdio_default_profile_has_only_9_tools_and_enforces_disabled_by_default() {
        let bridge = MockBridge::start(AgentGuardConfig::default()).await;
        let mut client = StdioClient::spawn(&bridge.socket_path, false).await;

        let tools = client.list_tools().await;
        assert_eq!(
            tools,
            COMPUTER_USE_TOOLS
                .iter()
                .map(|s| (*s).to_owned())
                .collect::<Vec<_>>()
        );
        assert!(tools.iter().all(|t| !t.starts_with("dev_")));

        let status = text_json(&client.call_tool("session_status", json!({})).await);
        assert_eq!(status["agent_state"], "disabled");

        let denied = client
            .call_tool(
                "agent_control",
                json!({ "action": "request_control", "reason": "test" }),
            )
            .await;
        assert_eq!(denied["isError"], true);
        let msg = denied["content"][0]["text"].as_str().unwrap();
        assert!(
            msg.contains("Disabled"),
            "expected Disabled error, got {msg}"
        );

        client.close().await;
    }

    #[tokio::test]
    async fn stdio_computer_use_end_to_end_and_safety_guardrails() {
        let cfg = AgentGuardConfig {
            enabled: true,
            require_session_approval: true,
            max_actions_per_sec: 5,
            human_takeover_cooldown_ms: 5_000,
            ..AgentGuardConfig::default()
        };
        let bridge = MockBridge::start(cfg).await;
        let mut client = StdioClient::spawn(&bridge.socket_path, false).await;

        // 1. Request control -> awaiting_approval
        let req_res = text_json(
            &client
                .call_tool(
                    "agent_control",
                    json!({ "action": "request_control", "reason": "UI check" }),
                )
                .await,
        );
        assert_eq!(req_res["state"], "awaiting_approval");

        // Actions fail before human approval.
        let unapproved = client
            .call_tool("keyboard_type", json!({ "text": "nope" }))
            .await;
        assert_eq!(unapproved["isError"], true);

        // Human approves session directly on the bridge.
        {
            let mut st = bridge.state.lock().await;
            let now = st.now_ms();
            assert_eq!(st.guard.approve_session(now).unwrap(), AgentState::Active);
        }

        // 2. screen_capture in PNG, JPEG, WebP + crop + DPI metadata
        for fmt in ["png", "jpeg", "webp"] {
            let cap = client
                .call_tool(
                    "screen_capture",
                    json!({
                        "format": fmt,
                        "crop": { "x": 0, "y": 0, "width": 32, "height": 18 },
                        "max_width": 16
                    }),
                )
                .await;
            assert_ne!(cap["isError"], true, "capture failed for {fmt}: {cap}");
            let content = cap["content"].as_array().unwrap();
            let img = content.iter().find(|c| c["type"] == "image").unwrap();
            assert_eq!(img["mimeType"], format!("image/{fmt}"));
            let meta = text_json(&cap);
            assert_eq!(meta["width"], 16);
            assert_eq!(meta["height"], 9);
            assert_eq!(meta["logical_width"], 32);
            assert_eq!(meta["logical_height"], 18);
            assert_eq!(meta["dpi_scale"], 2.0);
            assert_eq!(meta["spectator_isolated"], true);
        }

        // 3. wait_for_visual_change detects real pixel delta on frame 2
        {
            let mut st = bridge.state.lock().await;
            st.frame_seq = 0;
            st.mutate_on_second_frame = true;
        }
        let wait_res = client
            .call_tool(
                "wait_for_visual_change",
                json!({
                    "timeout_ms": 2000,
                    "min_diff_pct": 10.0,
                    "region": { "x": 0, "y": 0, "width": 32, "height": 18 },
                    "format": "png"
                }),
            )
            .await;
        assert_ne!(wait_res["isError"], true, "wait failed: {wait_res}");
        let wait_meta = text_json(&wait_res);
        assert_eq!(wait_meta["changed"], true);
        assert!(wait_meta["diff_pct"].as_f64().unwrap() > 90.0);
        assert!(
            wait_res["content"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["type"] == "image")
        );

        // 4. mouse_action validates logical coordinates via DisplayGeometry::logical_to_stream
        let oob = client
            .call_tool(
                "mouse_action",
                json!({ "kind": "click", "x": 999.0, "y": 5.0 }),
            )
            .await;
        assert_eq!(oob["isError"], true);

        let click = text_json(
            &client
                .call_tool(
                    "mouse_action",
                    json!({ "kind": "click", "x": 10.0, "y": 5.0, "button": "left" }),
                )
                .await,
        );
        assert_eq!(click["stream"]["x"], 20);
        assert_eq!(click["stream"]["y"], 10);

        // 5. keyboard_type, keyboard_hotkey, clipboard_set/get (redacted audit!)
        let typed = text_json(
            &client
                .call_tool("keyboard_type", json!({ "text": "hello rubylight" }))
                .await,
        );
        assert_eq!(typed["ok"], true);

        let hk = text_json(
            &client
                .call_tool("keyboard_hotkey", json!({ "keys": ["Ctrl", "C"] }))
                .await,
        );
        assert_eq!(hk["ok"], true);

        let _ = client
            .call_tool("clipboard_set", json!({ "text": "top-secret-password" }))
            .await;
        let clip = text_json(&client.call_tool("clipboard_get", json!({})).await);
        assert_eq!(clip["text"], "top-secret-password");

        // Verify rate limit rejects a burst (> 5 actions/s)
        let mut saw_rate_limited = false;
        for _ in 0..8 {
            let r = client
                .call_tool("keyboard_type", json!({ "text": "burst" }))
                .await;
            if r["isError"] == true {
                let text = r["content"][0]["text"].as_str().unwrap();
                if text.contains("RateLimited") {
                    saw_rate_limited = true;
                    break;
                }
            }
        }
        assert!(saw_rate_limited, "expected RateLimited under burst");

        // Verify clipboard secret never appears in audit_tail
        let audit_res = text_json(
            &client
                .call_tool(
                    "agent_control",
                    json!({ "action": "audit_tail", "limit": 64 }),
                )
                .await,
        );
        let audit_str = audit_res.to_string();
        assert!(
            !audit_str.contains("top-secret-password"),
            "clipboard secret leaked into audit log: {audit_str}"
        );
        assert!(audit_str.contains("<redacted 19 bytes>"));

        // 6. Human preemption pauses agent and releases held keys
        {
            let mut st = bridge.state.lock().await;
            let now = st.now_ms();
            st.guard.note_key_down("Shift".to_owned(), now);
            let released = st.guard.note_human_input(now).expect("must preempt");
            assert_eq!(released.keys, vec!["Shift".to_owned()]);
            st.released_events.push(released);
        }
        let after_preempt = client
            .call_tool("keyboard_type", json!({ "text": "blocked" }))
            .await;
        assert_eq!(after_preempt["isError"], true);
        assert!(
            after_preempt["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("Preempted")
        );

        // 7. Panic kill switch revokes control and releases held keys
        {
            let mut st = bridge.state.lock().await;
            let now = st.now_ms();
            st.guard.note_key_down("Alt".to_owned(), now);
            let released = st.guard.trigger_panic_kill_switch(now);
            assert_eq!(released.keys, vec!["Alt".to_owned()]);
        }
        let after_kill = client
            .call_tool(
                "agent_control",
                json!({ "action": "request_control", "reason": "retry" }),
            )
            .await;
        assert_eq!(after_kill["isError"], true);
        assert!(
            after_kill["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("KillSwitch")
        );

        // 8. Abrupt IPC disconnect triggers stuck-key release on the bridge
        {
            let mut st = bridge.state.lock().await;
            let now = st.now_ms();
            st.guard.note_key_down("Meta".to_owned(), now);
        }
        client.close().await;

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if bridge.active_conns.load(Ordering::SeqCst) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let st = bridge.state.lock().await;
        assert!(st.disconnect_count >= 1);
        assert_eq!(st.guard.held_keys_count(), 0);
        assert!(
            st.released_events
                .iter()
                .any(|r| r.keys.contains(&"Meta".to_owned())),
            "expected disconnect to release held Meta key"
        );
    }

    #[tokio::test]
    async fn stdio_dev_mode_lists_all_15_tools_and_round_trips() {
        let bridge = MockBridge::start(AgentGuardConfig::default()).await;
        let mut client = StdioClient::spawn(&bridge.socket_path, true).await;

        let tools = client.list_tools().await;
        let mut expected: Vec<String> = COMPUTER_USE_TOOLS
            .iter()
            .chain(DEV_TOOLS.iter())
            .map(|s| (*s).to_owned())
            .collect();
        expected.sort();
        assert_eq!(tools, expected);
        assert_eq!(tools.len(), 15);

        let telem = text_json(&client.call_tool("dev_telemetry", json!({})).await);
        assert_eq!(telem["frames"], 500);
        assert_eq!(telem["codec"], "hevc");

        let logs = text_json(
            &client
                .call_tool(
                    "dev_logs",
                    json!({ "level": "info", "target_prefix": "nightjar", "limit": 10 }),
                )
                .await,
        );
        assert_eq!(logs["entries"].as_array().unwrap().len(), 1);

        let cfg_res = text_json(
            &client
                .call_tool(
                    "dev_config",
                    json!({ "action": "switch_profile", "profile": "gaming" }),
                )
                .await,
        );
        assert_eq!(cfg_res["applied"], true);

        let fault = text_json(
            &client
                .call_tool(
                    "dev_fault_inject",
                    json!({ "kind": "packet_loss_pct", "value": 2.5, "duration_ms": 1000 }),
                )
                .await,
        );
        assert_eq!(fault["applied"], true);

        let wd = text_json(&client.call_tool("dev_watchdogs", json!({})).await);
        assert_eq!(wd["agent_watchdog_ok"], true);

        let bad_proc = client
            .call_tool(
                "dev_process",
                json!({ "process": "sh", "action": "status" }),
            )
            .await;
        assert_eq!(bad_proc["isError"], true);

        client.close().await;
    }

    #[tokio::test]
    async fn streamable_http_security_and_valid_mcp_roundtrip() {
        assert!(validate_loopback_addr("0.0.0.0:8080".parse().unwrap()).is_err());
        assert!(validate_loopback_addr("[::]:8080".parse().unwrap()).is_err());
        assert!(validate_loopback_addr("192.168.1.42:8080".parse().unwrap()).is_err());

        let bridge = MockBridge::start(AgentGuardConfig::default()).await;
        let ipc = Arc::new(McpIpcClient::new(
            IpcTargetMode::Auto,
            Some(bridge.socket_path.clone()),
        ));
        let token = "a".repeat(64);
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("local addr");
        let host = format!("127.0.0.1:{}", addr.port());
        let ct = CancellationToken::new();
        let router = build_http_router(HttpServerConfig {
            port: addr.port(),
            bearer_token: token.clone(),
            dev_enabled: false,
            ipc,
            cancellation_token: ct.clone(),
        });

        let server_task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        let init_body = serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "http-test", "version": "1.0" }
            }
        }))
        .unwrap();

        // Missing Bearer -> 401
        let (st, _) = raw_http_request(addr, &host, None, None, &init_body).await;
        assert_eq!(st, 401);

        // Wrong Bearer -> 401
        let (st, _) =
            raw_http_request(addr, &host, None, Some("Bearer wrong-token"), &init_body).await;
        assert_eq!(st, 401);

        // Evil Origin -> 403
        let auth = format!("Bearer {token}");
        let (st, _) = raw_http_request(
            addr,
            &host,
            Some("https://evil.example"),
            Some(&auth),
            &init_body,
        )
        .await;
        assert_eq!(st, 403);

        // Evil Host (DNS rebinding) -> 403
        let evil_host = format!("evil.example:{}", addr.port());
        let (st, _) = raw_http_request(addr, &evil_host, None, Some(&auth), &init_body).await;
        assert_eq!(st, 403);

        // Oversized body (> 2 MiB) -> 413
        let oversized = vec![b'x'; DEFAULT_MAX_HTTP_BODY_BYTES + 128];
        let (st, _) = raw_http_request(addr, &host, None, Some(&auth), &oversized).await;
        assert_eq!(st, 413);

        // Valid loopback Bearer initialize -> 200
        let (st, body) = raw_http_request(addr, &host, None, Some(&auth), &init_body).await;
        assert_eq!(st, 200, "unexpected body: {body}");
        assert!(
            body.contains("protocolVersion"),
            "body missing init result: {body}"
        );

        // Valid loopback Bearer tools/list -> 200 with exact 9 computer-use tools
        let list_body = serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/list",
            "params": {}
        }))
        .unwrap();
        let (st, body) = raw_http_request(addr, &host, None, Some(&auth), &list_body).await;
        assert_eq!(st, 200, "unexpected body: {body}");
        let parsed: Value = serde_json::from_str(&body).expect("JSON response");
        let mut names: Vec<String> = parsed["result"]["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            COMPUTER_USE_TOOLS
                .iter()
                .map(|s| (*s).to_owned())
                .collect::<Vec<_>>()
        );

        ct.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(2), server_task).await;
    }

    #[tokio::test]
    async fn real_host_unix_bridge_roundtrip_over_stdio_and_webp() {
        use butterpollo_session::mcp_bridge::{
            HostMcpBackend, HostMcpDispatcher, UnixMcpBridgeServer,
        };
        use butterpollo_session::session::Stats;
        use rubylight_native_api::mcp_ipc::{
            DevConfigAction, DevFaultKind, McpIpcError, MouseActionReq,
        };
        use std::sync::atomic::AtomicBool;

        struct LiveHostBackend {
            stats: Stats,
            killed: AtomicBool,
        }

        impl HostMcpBackend for LiveHostBackend {
            fn session_status(&self) -> (bool, String, Option<String>, DisplayGeometry) {
                (
                    true,
                    "workstation".to_owned(),
                    Some("Terminal".to_owned()),
                    DisplayGeometry {
                        stream_width: 16,
                        stream_height: 8,
                        logical_width: 8,
                        logical_height: 4,
                        dpi_scale: 2.0,
                        display_id: Some("spectator-1".to_owned()),
                        spectator_isolated: true,
                    },
                )
            }

            fn capture_frame_rgba(&self) -> Result<(u32, u32, Vec<u8>, u64), McpIpcError> {
                let mut rgba = Vec::with_capacity(16 * 8 * 4);
                for y in 0..8u32 {
                    for x in 0..16u32 {
                        rgba.extend_from_slice(&[(x * 16) as u8, (y * 32) as u8, 200, 255]);
                    }
                }
                Ok((16, 8, rgba, 1))
            }

            fn inject_mouse(
                &self,
                _req: &MouseActionReq,
                _geom: &DisplayGeometry,
            ) -> Result<(), McpIpcError> {
                Ok(())
            }

            fn inject_text(&self, _text: &str) -> Result<(), McpIpcError> {
                Ok(())
            }

            fn inject_hotkey(&self, _keys: &[String]) -> Result<(), McpIpcError> {
                Ok(())
            }

            fn release_held(&self, _release: &HeldRelease) {}

            fn clipboard_get(&self) -> Result<Option<String>, McpIpcError> {
                Ok(Some("host-clip".to_owned()))
            }

            fn clipboard_set(&self, _text: &str) -> Result<(), McpIpcError> {
                Ok(())
            }

            fn on_panic_kill_switch(&self) {
                self.killed.store(true, Ordering::SeqCst);
            }

            fn telemetry(&self) -> TelemetrySnapshot {
                self.stats.mcp_snapshot("AV1", 45_000, true, false)
            }

            fn logs(
                &self,
                _level: Option<&str>,
                _target_prefix: Option<&str>,
                _limit: usize,
            ) -> Vec<DevLogEntry> {
                Vec::new()
            }

            fn dev_config(
                &self,
                _action: DevConfigAction,
                _patch: Option<&Value>,
                _profile: Option<&str>,
            ) -> Result<Value, McpIpcError> {
                Ok(json!({ "mode": "workstation", "live_applied": true }))
            }

            fn dev_fault_inject(
                &self,
                _kind: DevFaultKind,
                _value: Option<f64>,
            ) -> Result<String, McpIpcError> {
                Ok("ok".to_owned())
            }

            fn dev_watchdogs(&self) -> WatchdogReport {
                WatchdogReport {
                    virtual_display_active: true,
                    virtual_display_orphaned: false,
                    audio_route_active: true,
                    audio_restored_cleanly: true,
                    held_keys_count: 0,
                    held_buttons_count: 0,
                    agent_watchdog_ok: true,
                }
            }
        }

        let dir = tempfile::tempdir().expect("tempdir");
        let sock_path = dir.path().join("rubylight").join("mcp.sock");
        let backend = Arc::new(LiveHostBackend {
            stats: Stats::default(),
            killed: AtomicBool::new(false),
        });
        backend.stats.frames.store(120, Ordering::Relaxed);
        backend.stats.packets.store(960, Ordering::Relaxed);

        let dispatcher = Arc::new(HostMcpDispatcher::new(
            AgentGuardConfig {
                enabled: true,
                require_session_approval: false,
                ..AgentGuardConfig::default()
            },
            Arc::clone(&backend) as Arc<dyn HostMcpBackend>,
            true,
        ));
        let server = UnixMcpBridgeServer::bind(&sock_path, Arc::clone(&dispatcher))
            .expect("bind real HostMcpDispatcher");

        let mut proc = StdioClient::spawn(&sock_path, true).await;

        let req_ctrl = proc
            .call_tool("agent_control", json!({ "action": "request_control" }))
            .await;
        assert_eq!(req_ctrl["isError"], Value::Bool(false));

        // Request WebP explicitly from rubylight-mcp -> bridge serves raw RGBA -> rubylight-mcp encodes WebP!
        let cap = proc
            .call_tool(
                "screen_capture",
                json!({ "format": "webp", "max_width": 8 }),
            )
            .await;
        assert_eq!(cap["isError"], Value::Bool(false), "cap: {cap}");
        let content = cap["content"].as_array().expect("content");
        assert_eq!(content[0]["mimeType"], "image/webp");
        let img_bytes = base64::engine::general_purpose::STANDARD
            .decode(content[0]["data"].as_str().expect("b64"))
            .expect("valid base64");
        assert_eq!(&img_bytes[..4], b"RIFF");
        assert_eq!(&img_bytes[8..12], b"WEBP");

        // Live lock-free Stats::mcp_snapshot through real HostMcpDispatcher!
        let tel = proc.call_tool("dev_telemetry", json!({})).await;
        assert_eq!(tel["isError"], Value::Bool(false), "tel: {tel}");
        let tel_text = tel["content"][0]["text"].as_str().unwrap();
        let tel_json: Value = serde_json::from_str(tel_text).unwrap();
        assert_eq!(tel_json["frames"], 120);
        assert_eq!(tel_json["codec"], "AV1");
        assert_eq!(tel_json["chroma_444"], true);

        // Panic kill switch propagates through HostMcpDispatcher to backend hook!
        dispatcher.trigger_panic_kill_switch(100);
        assert!(backend.killed.load(Ordering::SeqCst));
        let blocked = proc
            .call_tool("keyboard_type", json!({ "text": "no" }))
            .await;
        assert_eq!(blocked["isError"], Value::Bool(true));

        proc.close().await;
        server.shutdown();
    }
}
