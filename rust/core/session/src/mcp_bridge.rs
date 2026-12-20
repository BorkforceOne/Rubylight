//! Portable host MCP bridge core, safety-guard dispatcher, and Unix loopback IPC server.
//!
//! Connects the localhost MCP wire protocol (`rubylight_native_api::mcp_ipc`) to an
//! abstract [`HostMcpBackend`] so the exact same guardrail state machine, profile
//! separation, audit redaction, panic kill-switch, and stuck-key release logic runs
//! in Linux unit/E2E tests and inside the Windows Rubylight host runtime without
//! pulling in `rmcp` or transport dependencies.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use rubylight_native_api::mcp_ipc::{
    AgentControlAction, AgentGuard, AgentGuardConfig, AgentHudSnapshot, AgentState, BridgeInfo,
    CaptureCrop, CaptureFormat, DevConfigAction, DevFaultKind, DevLogEntry, DisplayGeometry,
    FrameCaptureResult, HeldRelease, IPC_PROTOCOL_VERSION, MAX_AUDIT_ENTRIES,
    MAX_IPC_REQUEST_BYTES, MAX_IPC_RESPONSE_BYTES, McpErrorCode, McpIpcError, McpIpcRequest,
    McpIpcResponse, McpOp, McpProfile, McpResult, McpTarget, MouseActionKind, MouseActionReq,
    MouseButton, SessionStatusResult, TelemetrySnapshot, WatchdogReport, redact_clipboard_summary,
};

/// Current wall-clock time in milliseconds since the Unix epoch.
pub fn unix_time_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u128::from(u64::MAX)) as u64)
        .unwrap_or(0)
}

/// Metadata describing an active isolated spectator virtual display lease.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpectatorDisplayLeaseInfo {
    pub display_id: String,
    pub width: u32,
    pub height: u32,
    pub dpi_scale_pct: u32,
    pub isolated: bool,
}

/// Platform-agnostic host operations exposed behind [`HostMcpDispatcher`].
pub trait HostMcpBackend: Send + Sync {
    /// Returns `(streaming, mode, active_app, geometry)`.
    fn session_status(&self) -> (bool, String, Option<String>, DisplayGeometry);

    /// Optional bridge identity and capability metadata surfaced on
    /// `session_status` JSON responses as additive `bridge_info`.
    fn bridge_info(&self) -> Option<BridgeInfo> {
        None
    }

    /// Requests an isolated spectator virtual display lease from the host.
    ///
    /// Backends without an available virtual display driver must return an
    /// explicit [`McpIpcError`] rather than pretending isolation is active.
    fn request_spectator_display(&self) -> Result<SpectatorDisplayLeaseInfo, McpIpcError> {
        Err(McpIpcError::new(
            McpErrorCode::Unsupported,
            "spectator virtual display is not supported on this backend",
        ))
    }

    /// Releases a previously acquired spectator virtual display lease.
    fn release_spectator_display(&self, _display_id: &str) {}

    /// Reports live verification status for any active spectator virtual display lease.
    ///
    /// Backends with dynamic topology recovery must override this so a failed
    /// recovery immediately invalidates `spectator_isolated` in `SessionStatus`
    /// until re-verified. Returns `None` by default, deferring to the acquired
    /// lease's `isolated` flag and the `geometry.spectator_isolated` reported by
    /// [`Self::session_status`].
    fn spectator_isolation_verified(&self) -> Option<bool> {
        None
    }

    /// Captures the active frame as packed RGBA8 bytes: `(width, height, rgba, seq)`.
    fn capture_frame_rgba(&self) -> Result<(u32, u32, Vec<u8>, u64), McpIpcError>;

    /// Injects a validated mouse action mapped through `geom`.
    fn inject_mouse(&self, req: &MouseActionReq, geom: &DisplayGeometry)
    -> Result<(), McpIpcError>;

    /// Injects Unicode text into the active target surface.
    fn inject_text(&self, text: &str) -> Result<(), McpIpcError>;

    /// Injects a key chord such as `["Ctrl", "Shift", "P"]`.
    fn inject_hotkey(&self, keys: &[String]) -> Result<(), McpIpcError>;

    /// Releases any held keyboard keys and mouse buttons tracked by [`AgentGuard`].
    fn release_held(&self, release: &HeldRelease);

    /// Reads the host clipboard text, or `None` if empty / non-text.
    fn clipboard_get(&self) -> Result<Option<String>, McpIpcError>;

    /// Replaces the host clipboard text.
    fn clipboard_set(&self, text: &str) -> Result<(), McpIpcError>;

    /// Invoked immediately when the panic kill switch fires (e.g. interrupts
    /// `WorkstationRuntime` and tears down active agent actions).
    fn on_panic_kill_switch(&self);

    /// Returns a lock-free telemetry snapshot.
    fn telemetry(&self) -> TelemetrySnapshot;

    /// Returns up to `limit` buffered diagnostic log entries.
    fn logs(
        &self,
        level: Option<&str>,
        target_prefix: Option<&str>,
        limit: usize,
    ) -> Vec<DevLogEntry>;

    /// Inspects or updates developer configuration (Profile B only).
    fn dev_config(
        &self,
        action: DevConfigAction,
        patch: Option<&serde_json::Value>,
        profile: Option<&str>,
    ) -> Result<serde_json::Value, McpIpcError>;

    /// Injects or clears a synthetic test fault (Profile B only).
    fn dev_fault_inject(
        &self,
        kind: DevFaultKind,
        value: Option<f64>,
    ) -> Result<String, McpIpcError>;

    /// Reports virtual display, audio route, and watchdog health (Profile B only).
    fn dev_watchdogs(&self) -> WatchdogReport;
}

/// Host MCP request dispatcher enforcing [`McpProfile`] separation and every
/// [`AgentGuard`] safety rule before invoking [`HostMcpBackend`].
///
/// The guard mutex is always released before calling into [`HostMcpBackend`] so
/// slow capture, clipboard, or injection operations never block panic kill-switch
/// handling, human-input preemption, or HUD snapshot polling.
pub struct HostMcpDispatcher {
    guard: Mutex<AgentGuard>,
    spectator_lease: Mutex<Option<SpectatorDisplayLeaseInfo>>,
    backend: Arc<dyn HostMcpBackend>,
    allow_dev: bool,
}

impl HostMcpDispatcher {
    /// Creates a new dispatcher with explicit guard configuration and dev-profile opt-in.
    pub fn new(
        config: AgentGuardConfig,
        backend: Arc<dyn HostMcpBackend>,
        allow_dev: bool,
    ) -> Self {
        Self {
            guard: Mutex::new(AgentGuard::new(config)),
            spectator_lease: Mutex::new(None),
            backend,
            allow_dev,
        }
    }

    /// Creates a fail-closed dispatcher (disabled by default, dev profile disabled).
    pub fn disabled(backend: Arc<dyn HostMcpBackend>) -> Self {
        Self::new(AgentGuardConfig::default(), backend, false)
    }

    /// Returns whether Profile B (`dev_*`) operations are permitted.
    pub fn allow_dev(&self) -> bool {
        self.allow_dev
    }

    /// Returns the currently effective [`AgentGuardConfig`].
    pub fn config(&self) -> AgentGuardConfig {
        self.lock_guard().config().clone()
    }

    /// Returns the display ID of the currently held spectator virtual display lease, if any.
    pub fn active_spectator_display_id(&self) -> Option<String> {
        self.lock_spectator_lease()
            .as_ref()
            .map(|lease| lease.display_id.clone())
    }

    /// Returns a lightweight safety HUD snapshot for the Host Web Console.
    pub fn hud_snapshot(&self, now_ms: u64) -> AgentHudSnapshot {
        self.lock_guard().hud_snapshot(now_ms)
    }

    /// Records human input and immediately releases any preempted agent inputs.
    pub fn note_human_input(&self, now_ms: u64) -> Option<HeldRelease> {
        let held = self.lock_guard().note_human_input(now_ms);
        if let Some(release) = held.as_ref().filter(|r| !r.is_empty()) {
            self.backend.release_held(release);
        }
        held
    }

    /// Triggers the panic kill switch, releases held inputs and any spectator
    /// display lease, and notifies [`HostMcpBackend::on_panic_kill_switch`].
    pub fn trigger_panic_kill_switch(&self, now_ms: u64) -> HeldRelease {
        let held = self.lock_guard().trigger_panic_kill_switch(now_ms);
        if !held.is_empty() {
            self.backend.release_held(&held);
        }
        self.release_spectator_lease_if_held();
        self.backend.on_panic_kill_switch();
        held
    }

    /// Resets the panic kill switch after explicit local human UI action.
    pub fn reset_kill_local(&self) {
        self.lock_guard().reset_kill_switch();
    }

    /// Resets the panic kill switch after explicit human action.
    pub fn reset_kill_switch(&self) {
        self.reset_kill_local();
    }

    /// Approves a pending session request from the local human operator UI.
    pub fn approve_local(&self, now_ms: u64) -> Result<AgentState, McpIpcError> {
        self.lock_guard().approve_session(now_ms)
    }

    /// Approves a pending session request from the human operator UI.
    pub fn approve_session(&self, now_ms: u64) -> Result<AgentState, McpIpcError> {
        self.approve_local(now_ms)
    }

    /// Denies a pending or active session from the local human operator UI and
    /// releases any held inputs and spectator lease.
    pub fn deny_local(&self, now_ms: u64) -> HeldRelease {
        let held = self.lock_guard().deny_session(now_ms);
        if !held.is_empty() {
            self.backend.release_held(&held);
        }
        self.release_spectator_lease_if_held();
        held
    }

    /// Denies a pending or active session and releases any held inputs and spectator lease.
    pub fn deny_session(&self, now_ms: u64) -> HeldRelease {
        self.deny_local(now_ms)
    }

    /// Updates guardrail configuration and releases held inputs / spectator lease if disabled.
    pub fn update_config(&self, config: AgentGuardConfig) -> HeldRelease {
        let should_release_spectator = !config.enabled || !config.prefer_spectator_virtual_display;
        let held = self.lock_guard().update_config(config);
        if !held.is_empty() {
            self.backend.release_held(&held);
        }
        if should_release_spectator {
            self.release_spectator_lease_if_held();
        }
        held
    }

    /// Runs the stuck-key/button watchdog sweep and releases timed-out inputs.
    pub fn sweep_watchdog(&self, now_ms: u64) -> HeldRelease {
        let held = self.lock_guard().sweep_watchdog(now_ms);
        if !held.is_empty() {
            self.backend.release_held(&held);
        }
        held
    }

    /// Releases the active agent lease, any held inputs, and any spectator lease on disconnect.
    pub fn on_client_disconnect(&self, now_ms: u64) -> HeldRelease {
        let held = self.lock_guard().on_client_disconnect(now_ms);
        if !held.is_empty() {
            self.backend.release_held(&held);
        }
        self.release_spectator_lease_if_held();
        held
    }

    /// Dispatches one JSON-encoded [`McpIpcRequest`] line and returns a JSON response line.
    pub fn handle_json_line(&self, line: &str, now_ms: u64) -> String {
        let resp = if line.len() > MAX_IPC_REQUEST_BYTES {
            McpIpcResponse::err(
                0,
                McpErrorCode::Invalid,
                format!("request exceeds {MAX_IPC_REQUEST_BYTES} bytes"),
            )
        } else {
            match serde_json::from_str::<McpIpcRequest>(line) {
                Ok(req) => self.handle_request(req, now_ms),
                Err(err) => McpIpcResponse::err(
                    0,
                    McpErrorCode::Invalid,
                    format!("malformed MCP IPC request: {err}"),
                ),
            }
        };

        let is_session_status = matches!(resp.result, Some(McpResult::SessionStatus(_)));
        let encoded = match serde_json::to_value(&resp) {
            Ok(mut value) => {
                if resp.ok
                    && is_session_status
                    && let Some(mut info) = self.backend.bridge_info()
                {
                    info.effective_guard_config = Some(self.lock_guard().config().clone());
                    if let (Some(result_obj), Ok(info_val)) = (
                        value.get_mut("result").and_then(|v| v.as_object_mut()),
                        serde_json::to_value(info),
                    ) {
                        result_obj.insert("bridge_info".to_owned(), info_val);
                    }
                }
                serde_json::to_string(&value)
            }
            Err(err) => Err(err),
        };
        let encoded = match encoded {
            Ok(s) => s,
            Err(err) => {
                let fallback = McpIpcResponse::err(
                    resp.id,
                    McpErrorCode::Internal,
                    format!("failed to serialize MCP IPC response: {err}"),
                );
                serde_json::to_string(&fallback).unwrap_or_else(|_| {
                    r#"{"id":0,"ok":false,"error":{"code":"internal","message":"serialization failed"}}"#
                        .to_owned()
                })
            }
        };

        if encoded.len() > MAX_IPC_RESPONSE_BYTES {
            let too_big = McpIpcResponse::err(
                resp.id,
                McpErrorCode::Internal,
                format!("response exceeds {MAX_IPC_RESPONSE_BYTES} bytes"),
            );
            serde_json::to_string(&too_big).unwrap_or_else(|_| {
                r#"{"id":0,"ok":false,"error":{"code":"internal","message":"response too large"}}"#
                    .to_owned()
            })
        } else {
            encoded
        }
    }

    /// Dispatches one typed [`McpIpcRequest`].
    pub fn handle_request(&self, req: McpIpcRequest, now_ms: u64) -> McpIpcResponse {
        let id = req.id;
        if req.version != IPC_PROTOCOL_VERSION {
            return McpIpcResponse::err(
                id,
                McpErrorCode::Unsupported,
                format!(
                    "unsupported IPC protocol version {} (expected {IPC_PROTOCOL_VERSION})",
                    req.version
                ),
            );
        }

        if req.op.required_profile() == McpProfile::Dev {
            if !self.allow_dev {
                return McpIpcResponse::err(
                    id,
                    McpErrorCode::Disabled,
                    "dev profile is disabled on this host bridge",
                );
            }
            if req.profile != McpProfile::Dev {
                return McpIpcResponse::err(
                    id,
                    McpErrorCode::Unsupported,
                    "dev operation requires the dev MCP profile",
                );
            }
        }

        match self.dispatch_op(req.op, now_ms) {
            Ok(result) => McpIpcResponse::ok(id, result),
            Err(err) => McpIpcResponse::err(id, err.code, err.message),
        }
    }

    fn dispatch_op(&self, op: McpOp, now_ms: u64) -> Result<McpResult, McpIpcError> {
        match op {
            McpOp::SessionStatus => {
                let (streaming, mode, active_app, mut geometry) = self.backend.session_status();
                let lease = self.lock_spectator_lease().clone();
                if let Some(lease) = lease {
                    let verified = self
                        .backend
                        .spectator_isolation_verified()
                        .unwrap_or(lease.isolated && geometry.spectator_isolated);
                    geometry.spectator_isolated = verified;
                    geometry.display_id = verified.then_some(lease.display_id);
                }
                let guard = self.lock_guard();
                let agent_state = guard.state(now_ms);
                Ok(McpResult::SessionStatus(SessionStatusResult {
                    target: McpTarget::Host,
                    streaming,
                    mode,
                    active_app,
                    geometry,
                    agent_state,
                    human_override_active: agent_state == AgentState::HumanPaused,
                    cooldown_remaining_ms: guard.cooldown_remaining_ms(now_ms),
                    takeover_hotkey: guard.config().panic_hotkey.clone(),
                    held_keys: guard.held_keys_count(),
                    held_buttons: guard.held_buttons_count(),
                    audit_count: guard.audit_len(),
                }))
            }
            McpOp::AgentControl {
                action,
                reason,
                limit,
            } => self.handle_agent_control(action, reason, limit, now_ms),
            McpOp::ScreenCapture {
                crop,
                max_width,
                max_height,
                format,
                quality: _,
                raw_rgba,
            } => self.handle_screen_capture(crop, max_width, max_height, format, raw_rgba, now_ms),
            McpOp::MouseAction(mouse_req) => self.handle_mouse_action(mouse_req, now_ms),
            McpOp::KeyboardType { text } => {
                let summary = format!("{} chars", text.chars().count());
                self.lock_guard()
                    .authorize_action(now_ms, "keyboard_type", &summary)?;
                self.backend.inject_text(&text)?;
                Ok(McpResult::Ack { detail: None })
            }
            McpOp::KeyboardHotkey { keys } => {
                if keys.is_empty() {
                    return Err(McpIpcError::new(
                        McpErrorCode::Invalid,
                        "hotkey must include at least one key",
                    ));
                }
                let summary = keys.join("+");
                self.lock_guard()
                    .authorize_action(now_ms, "keyboard_hotkey", &summary)?;
                self.backend.inject_hotkey(&keys)?;
                Ok(McpResult::Ack { detail: None })
            }
            McpOp::ClipboardGet => {
                self.lock_guard().authorize_action(
                    now_ms,
                    "clipboard_get",
                    &redact_clipboard_summary(0),
                )?;
                let text = self.backend.clipboard_get()?.unwrap_or_default();
                Ok(McpResult::Clipboard { text })
            }
            McpOp::ClipboardSet { text } => {
                self.lock_guard().authorize_action(
                    now_ms,
                    "clipboard_set",
                    &redact_clipboard_summary(text.len()),
                )?;
                self.backend.clipboard_set(&text)?;
                Ok(McpResult::Ack { detail: None })
            }
            McpOp::DevTelemetry => Ok(McpResult::DevTelemetry(self.backend.telemetry())),
            McpOp::DevLogs {
                level,
                target,
                limit,
            } => Ok(McpResult::DevLogs {
                entries: self.backend.logs(
                    level.as_deref(),
                    target.as_deref(),
                    limit.unwrap_or(100),
                ),
            }),
            McpOp::DevConfig {
                action,
                key,
                value_json,
                profile,
            } => self.handle_dev_config(action, key, value_json, profile),
            McpOp::DevFaultInject {
                kind,
                value,
                duration_ms: _,
            } => {
                let detail = self.backend.dev_fault_inject(kind, value)?;
                Ok(McpResult::DevFaultInject {
                    applied: true,
                    detail: Some(detail),
                })
            }
            McpOp::DevWatchdogs => {
                let mut report = self.backend.dev_watchdogs();
                let guard = self.lock_guard();
                report.held_keys_count = guard.held_keys_count();
                report.held_buttons_count = guard.held_buttons_count();
                Ok(McpResult::DevWatchdogs(report))
            }
        }
    }

    fn handle_agent_control(
        &self,
        action: AgentControlAction,
        reason: Option<String>,
        limit: Option<usize>,
        now_ms: u64,
    ) -> Result<McpResult, McpIpcError> {
        let mut release = HeldRelease::default();
        let mut release_spectator = false;
        let mut audit = None;
        let mut spectator_display_id = None;
        let mut detail = None;

        let (state, hud) = match action {
            AgentControlAction::RequestControl => {
                let mut guard = self.lock_guard();
                let state = guard.request_control(now_ms, reason.as_deref())?;
                (state, guard.hud_snapshot(now_ms))
            }
            AgentControlAction::ReleaseControl => {
                let mut guard = self.lock_guard();
                release = guard.release_control(now_ms);
                release_spectator = true;
                (guard.state(now_ms), guard.hud_snapshot(now_ms))
            }
            AgentControlAction::SelectSpectatorDisplay => {
                let (enabled, prefer_spectator) = {
                    let guard = self.lock_guard();
                    (
                        guard.config().enabled,
                        guard.config().prefer_spectator_virtual_display,
                    )
                };
                if !enabled {
                    return Err(McpIpcError::new(
                        McpErrorCode::Disabled,
                        "MCP computer use is disabled in host configuration",
                    ));
                }
                if !prefer_spectator {
                    return Err(McpIpcError::new(
                        McpErrorCode::Disabled,
                        "spectator virtual display is disabled (mcp_spectator_virtual_display = false)",
                    ));
                }
                let existing = self.lock_spectator_lease().clone();
                let existing_verified = existing.and_then(|lease| {
                    let verified = self
                        .backend
                        .spectator_isolation_verified()
                        .unwrap_or(lease.isolated);
                    verified.then_some(lease.display_id)
                });
                if let Some(existing_id) = existing_verified {
                    spectator_display_id = Some(existing_id);
                    detail = Some("spectator virtual display lease active".to_owned());
                } else {
                    let lease = self.backend.request_spectator_display()?;
                    let still_allowed = {
                        let guard = self.lock_guard();
                        guard.config().enabled && guard.config().prefer_spectator_virtual_display
                    };
                    if !still_allowed {
                        self.backend.release_spectator_display(&lease.display_id);
                        return Err(McpIpcError::new(
                            McpErrorCode::Disabled,
                            "spectator virtual display was disabled while acquiring lease",
                        ));
                    }
                    let new_id = lease.display_id.clone();
                    spectator_display_id = Some(new_id.clone());
                    detail = Some("spectator virtual display lease acquired".to_owned());
                    let replaced = self.lock_spectator_lease().replace(lease);
                    if let Some(old) = replaced
                        && old.display_id != new_id
                    {
                        self.backend.release_spectator_display(&old.display_id);
                    }
                }
                let guard = self.lock_guard();
                (guard.state(now_ms), guard.hud_snapshot(now_ms))
            }
            AgentControlAction::PauseForHuman => {
                let mut guard = self.lock_guard();
                if let Some(held) = guard.note_human_input(now_ms) {
                    release = held;
                }
                (guard.state(now_ms), guard.hud_snapshot(now_ms))
            }
            AgentControlAction::ApproveSession
            | AgentControlAction::DenySession
            | AgentControlAction::ResetKillSwitch => {
                return Err(McpIpcError::new(
                    McpErrorCode::Unsupported,
                    "human approval, denial, and kill-switch reset are local UI actions and cannot be triggered over MCP IPC",
                ));
            }
            AgentControlAction::Status => {
                let guard = self.lock_guard();
                (guard.state(now_ms), guard.hud_snapshot(now_ms))
            }
            AgentControlAction::AuditTail => {
                let guard = self.lock_guard();
                let entries = guard.audit_tail(limit.unwrap_or(MAX_AUDIT_ENTRIES));
                audit = Some(entries);
                (guard.state(now_ms), guard.hud_snapshot(now_ms))
            }
        };

        if !release.is_empty() {
            self.backend.release_held(&release);
        }
        if release_spectator {
            self.release_spectator_lease_if_held();
        }

        Ok(McpResult::AgentControl {
            state,
            hud: Some(hud),
            audit,
            spectator_display_id,
            detail,
        })
    }

    fn handle_screen_capture(
        &self,
        crop: Option<CaptureCrop>,
        max_width: Option<u32>,
        max_height: Option<u32>,
        format: Option<CaptureFormat>,
        raw_rgba: bool,
        now_ms: u64,
    ) -> Result<McpResult, McpIpcError> {
        if !raw_rgba && matches!(format, Some(CaptureFormat::Webp | CaptureFormat::Jpeg)) {
            return Err(McpIpcError::new(
                McpErrorCode::Unsupported,
                "only PNG and raw RGBA capture formats are supported by the host bridge",
            ));
        }

        self.lock_guard()
            .authorize_action(now_ms, "screen_capture", "frame")?;

        let (_, _, _, geometry) = self.backend.session_status();
        let (src_w, src_h, src_rgba, seq) = self.backend.capture_frame_rgba()?;
        let expected_len = (src_w as usize)
            .checked_mul(src_h as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| McpIpcError::new(McpErrorCode::Internal, "frame size overflow"))?;
        if src_rgba.len() != expected_len {
            return Err(McpIpcError::new(
                McpErrorCode::Internal,
                format!(
                    "captured RGBA buffer length {} does not match {src_w}x{src_h}x4",
                    src_rgba.len()
                ),
            ));
        }

        let (mut width, mut height, mut rgba) = match crop {
            Some(c) => crop_rgba(src_w, src_h, &src_rgba, c)?,
            None => (src_w, src_h, src_rgba),
        };

        if let Some((target_w, target_h)) = scaled_dimensions(width, height, max_width, max_height)
        {
            rgba = downscale_rgba_nearest(width, height, &rgba, target_w, target_h);
            width = target_w;
            height = target_h;
        }

        let frame_hash = fnv1a_64(&rgba);
        let (rgba_base64, encoded_base64, out_format) = if raw_rgba {
            (Some(base64_encode(&rgba)), None, None)
        } else {
            let png_bytes = encode_png(width, height, &rgba)?;
            (
                None,
                Some(base64_encode(&png_bytes)),
                Some(CaptureFormat::Png),
            )
        };

        Ok(McpResult::ScreenCapture(FrameCaptureResult {
            width,
            height,
            rgba_base64,
            encoded_base64,
            format: out_format,
            geometry,
            seq,
            frame_hash,
        }))
    }

    fn handle_mouse_action(
        &self,
        mouse_req: MouseActionReq,
        now_ms: u64,
    ) -> Result<McpResult, McpIpcError> {
        let (_, _, _, geom) = self.backend.session_status();
        validate_mouse_req(&mouse_req, &geom)?;
        let summary = format!("{:?}", mouse_req.kind);
        let button = mouse_req.button.unwrap_or(MouseButton::Left);

        {
            let mut guard = self.lock_guard();
            guard.authorize_action(now_ms, "mouse_action", &summary)?;
            match mouse_req.kind {
                MouseActionKind::Down => guard.note_button_down(button, now_ms),
                MouseActionKind::Up => guard.note_button_up(button, now_ms),
                MouseActionKind::Move
                | MouseActionKind::Click
                | MouseActionKind::DoubleClick
                | MouseActionKind::RightClick
                | MouseActionKind::Drag
                | MouseActionKind::Scroll => {}
            }
        }

        if let Err(err) = self.backend.inject_mouse(&mouse_req, &geom) {
            if mouse_req.kind == MouseActionKind::Down {
                self.lock_guard().note_button_up(button, now_ms);
            }
            return Err(err);
        }

        Ok(McpResult::Ack { detail: None })
    }

    fn handle_dev_config(
        &self,
        action: DevConfigAction,
        key: Option<String>,
        value_json: Option<String>,
        profile: Option<String>,
    ) -> Result<McpResult, McpIpcError> {
        let patch = match (key, value_json) {
            (Some(k), Some(raw)) => {
                let parsed: serde_json::Value = serde_json::from_str(&raw).map_err(|err| {
                    McpIpcError::new(
                        McpErrorCode::Invalid,
                        format!("invalid value_json for key {k:?}: {err}"),
                    )
                })?;
                let mut map = serde_json::Map::new();
                map.insert(k, parsed);
                Some(serde_json::Value::Object(map))
            }
            (Some(k), None) => {
                let mut map = serde_json::Map::new();
                map.insert(k, serde_json::Value::Null);
                Some(serde_json::Value::Object(map))
            }
            (None, Some(raw)) => {
                let parsed: serde_json::Value = serde_json::from_str(&raw).map_err(|err| {
                    McpIpcError::new(
                        McpErrorCode::Invalid,
                        format!("invalid value_json payload: {err}"),
                    )
                })?;
                Some(parsed)
            }
            (None, None) => None,
        };

        let value = self
            .backend
            .dev_config(action, patch.as_ref(), profile.as_deref())?;
        let json = serde_json::to_string(&value).map_err(|err| {
            McpIpcError::new(
                McpErrorCode::Internal,
                format!("failed to serialize dev config response: {err}"),
            )
        })?;
        Ok(McpResult::DevConfig {
            json: Some(json),
            applied: Some(matches!(
                action,
                DevConfigAction::Patch | DevConfigAction::SwitchProfile
            )),
            detail: None,
        })
    }

    fn lock_guard(&self) -> MutexGuard<'_, AgentGuard> {
        self.guard
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_spectator_lease(&self) -> MutexGuard<'_, Option<SpectatorDisplayLeaseInfo>> {
        self.spectator_lease
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn release_spectator_lease_if_held(&self) {
        let held = self.lock_spectator_lease().take();
        if let Some(lease) = held {
            self.backend.release_spectator_display(&lease.display_id);
        }
    }
}

impl Drop for HostMcpDispatcher {
    fn drop(&mut self) {
        if let Some(lease) = self.lock_spectator_lease().take() {
            self.backend.release_spectator_display(&lease.display_id);
        }
    }
}

fn validate_mouse_req(req: &MouseActionReq, geom: &DisplayGeometry) -> Result<(), McpIpcError> {
    let check_xy = |x: Option<f64>, y: Option<f64>, label: &str| -> Result<(), McpIpcError> {
        match (x, y) {
            (Some(px), Some(py)) => geom
                .logical_to_stream(px, py)
                .map(|_| ())
                .map_err(|msg| McpIpcError::new(McpErrorCode::Invalid, format!("{label}: {msg}"))),
            (None, None) if req.kind == MouseActionKind::Scroll => Ok(()),
            _ => Err(McpIpcError::new(
                McpErrorCode::Invalid,
                format!("{label} requires both x and y coordinates"),
            )),
        }
    };

    match req.kind {
        MouseActionKind::Scroll => check_xy(req.x, req.y, "scroll"),
        MouseActionKind::Drag => {
            check_xy(req.x, req.y, "drag start")?;
            check_xy(req.to_x, req.to_y, "drag end")
        }
        MouseActionKind::Move
        | MouseActionKind::Click
        | MouseActionKind::DoubleClick
        | MouseActionKind::RightClick
        | MouseActionKind::Down
        | MouseActionKind::Up => check_xy(req.x, req.y, "pointer"),
    }
}

fn crop_rgba(
    src_w: u32,
    src_h: u32,
    src: &[u8],
    crop: CaptureCrop,
) -> Result<(u32, u32, Vec<u8>), McpIpcError> {
    if crop.width == 0 || crop.height == 0 {
        return Err(McpIpcError::new(
            McpErrorCode::Invalid,
            "crop dimensions must be nonzero",
        ));
    }
    let end_x = crop
        .x
        .checked_add(crop.width)
        .ok_or_else(|| McpIpcError::new(McpErrorCode::Invalid, "crop x overflow"))?;
    let end_y = crop
        .y
        .checked_add(crop.height)
        .ok_or_else(|| McpIpcError::new(McpErrorCode::Invalid, "crop y overflow"))?;
    if end_x > src_w || end_y > src_h {
        return Err(McpIpcError::new(
            McpErrorCode::Invalid,
            "crop rectangle exceeds captured frame bounds",
        ));
    }

    let row_bytes = crop.width as usize * 4;
    let src_stride = src_w as usize * 4;
    let mut out = Vec::with_capacity(row_bytes * crop.height as usize);
    for y in crop.y..end_y {
        let start = y as usize * src_stride + crop.x as usize * 4;
        out.extend_from_slice(&src[start..start + row_bytes]);
    }
    Ok((crop.width, crop.height, out))
}

fn scaled_dimensions(
    width: u32,
    height: u32,
    max_width: Option<u32>,
    max_height: Option<u32>,
) -> Option<(u32, u32)> {
    if width == 0 || height == 0 {
        return None;
    }
    let scale_w = max_width
        .filter(|&mw| mw > 0 && mw < width)
        .map(|mw| f64::from(mw) / f64::from(width))
        .unwrap_or(1.0);
    let scale_h = max_height
        .filter(|&mh| mh > 0 && mh < height)
        .map(|mh| f64::from(mh) / f64::from(height))
        .unwrap_or(1.0);
    let scale = scale_w.min(scale_h);
    if scale >= 1.0 {
        return None;
    }
    let target_w = ((f64::from(width) * scale).round() as u32).max(1);
    let target_h = ((f64::from(height) * scale).round() as u32).max(1);
    if target_w == width && target_h == height {
        None
    } else {
        Some((target_w, target_h))
    }
}

fn downscale_rgba_nearest(src_w: u32, src_h: u32, src: &[u8], dst_w: u32, dst_h: u32) -> Vec<u8> {
    let mut out = vec![0u8; dst_w as usize * dst_h as usize * 4];
    for dy in 0..dst_h {
        let sy = ((u64::from(dy) * u64::from(src_h)) / u64::from(dst_h)) as usize;
        for dx in 0..dst_w {
            let sx = ((u64::from(dx) * u64::from(src_w)) / u64::from(dst_w)) as usize;
            let src_idx = (sy * src_w as usize + sx) * 4;
            let dst_idx = (dy as usize * dst_w as usize + dx as usize) * 4;
            out[dst_idx..dst_idx + 4].copy_from_slice(&src[src_idx..src_idx + 4]);
        }
    }
    out
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, McpIpcError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|err| {
            McpIpcError::new(
                McpErrorCode::Internal,
                format!("PNG header encode failed: {err}"),
            )
        })?;
        writer.write_image_data(rgba).map_err(|err| {
            McpIpcError::new(
                McpErrorCode::Internal,
                format!("PNG pixel encode failed: {err}"),
            )
        })?;
    }
    Ok(out)
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(unix)]
pub use unix_server::{UnixMcpBridgeServer, default_unix_socket_path};

#[cfg(unix)]
mod unix_server {
    use super::*;
    use std::io::{BufRead, BufReader, ErrorKind, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::JoinHandle;
    use std::time::Duration;

    const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(15);
    const CLIENT_IO_TIMEOUT: Duration = Duration::from_millis(250);

    #[cfg(target_os = "linux")]
    mod peer_cred {
        use std::ffi::{c_int, c_void};
        use std::os::fd::AsRawFd;
        use std::os::unix::net::UnixStream;

        const SOL_SOCKET: c_int = 1;
        const SO_PEERCRED: c_int = 17;

        #[repr(C)]
        struct UCred {
            pid: i32,
            uid: u32,
            gid: u32,
        }

        unsafe extern "C" {
            fn getsockopt(
                sockfd: c_int,
                level: c_int,
                optname: c_int,
                optval: *mut c_void,
                optlen: *mut u32,
            ) -> c_int;
            fn geteuid() -> u32;
        }

        pub fn current_euid() -> u32 {
            // SAFETY: `geteuid` takes no arguments and cannot fail.
            unsafe { geteuid() }
        }

        pub fn same_user(stream: &UnixStream) -> bool {
            let mut cred = UCred {
                pid: 0,
                uid: u32::MAX,
                gid: u32::MAX,
            };
            let mut len = std::mem::size_of::<UCred>() as u32;
            // SAFETY: `stream` owns a valid Unix socket descriptor, `cred` is
            // initialized and properly aligned for `SO_PEERCRED`, and `len` is
            // set to its exact byte size.
            let rc = unsafe {
                getsockopt(
                    stream.as_raw_fd(),
                    SOL_SOCKET,
                    SO_PEERCRED,
                    (&raw mut cred).cast(),
                    &mut len,
                )
            };
            rc == 0 && len as usize == std::mem::size_of::<UCred>() && cred.uid == current_euid()
        }
    }

    #[cfg(all(unix, not(target_os = "linux")))]
    mod peer_cred {
        use std::ffi::c_int;
        use std::os::fd::AsRawFd;
        use std::os::unix::net::UnixStream;

        unsafe extern "C" {
            fn getpeereid(s: c_int, euid: *mut u32, egid: *mut u32) -> c_int;
            fn geteuid() -> u32;
        }

        pub fn current_euid() -> u32 {
            // SAFETY: `geteuid` takes no arguments and cannot fail.
            unsafe { geteuid() }
        }

        pub fn same_user(stream: &UnixStream) -> bool {
            let (mut uid, mut gid) = (u32::MAX, u32::MAX);
            // SAFETY: `stream` owns a valid Unix socket descriptor and `uid`/`gid`
            // are valid writable stack locals.
            let rc = unsafe { getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) };
            rc == 0 && uid == current_euid()
        }
    }

    /// Returns the default Unix domain socket path for the host MCP bridge.
    pub fn default_unix_socket_path() -> PathBuf {
        if let Some(runtime_dir) = std::env::var_os("XDG_RUNTIME_DIR")
            && !runtime_dir.is_empty()
        {
            return PathBuf::from(runtime_dir)
                .join("rubylight")
                .join("mcp.sock");
        }
        std::env::temp_dir()
            .join(format!("rubylight-mcp-{}", peer_cred::current_euid()))
            .join("mcp.sock")
    }

    /// Localhost Unix domain socket server exposing a [`HostMcpDispatcher`] over
    /// newline-delimited JSON inside a `0700` directory with `SO_PEERCRED` same-UID
    /// verification and automatic socket unlink on drop.
    pub struct UnixMcpBridgeServer {
        path: PathBuf,
        shutdown: Arc<AtomicBool>,
        accept_thread: Option<JoinHandle<()>>,
    }

    impl UnixMcpBridgeServer {
        /// Binds `path` (creating its parent directory with mode `0700`) and spawns
        /// the accept loop thread.
        pub fn bind(
            path: impl Into<PathBuf>,
            dispatcher: Arc<HostMcpDispatcher>,
        ) -> std::io::Result<Self> {
            let path = path.into();
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)?;
                std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))?;
            }

            let listener = match UnixListener::bind(&path) {
                Ok(listener) => listener,
                Err(err) if err.kind() == ErrorKind::AddrInUse => {
                    if UnixStream::connect(&path).is_ok() {
                        return Err(std::io::Error::new(
                            ErrorKind::AddrInUse,
                            "another MCP bridge server is already listening on this socket",
                        ));
                    }
                    std::fs::remove_file(&path)?;
                    UnixListener::bind(&path)?
                }
                Err(err) => return Err(err),
            };

            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            listener.set_nonblocking(true)?;

            let shutdown = Arc::new(AtomicBool::new(false));
            let thread_shutdown = Arc::clone(&shutdown);
            let accept_thread = std::thread::Builder::new()
                .name("rubylight-mcp-unix".to_owned())
                .spawn(move || accept_loop(listener, dispatcher, thread_shutdown))?;

            Ok(Self {
                path,
                shutdown,
                accept_thread: Some(accept_thread),
            })
        }

        /// Returns the filesystem path of the bound Unix socket.
        pub fn path(&self) -> &Path {
            &self.path
        }

        /// Signals the accept loop to stop, joins it, and unlinks the socket file.
        pub fn shutdown(mut self) {
            self.stop_inner();
        }

        fn stop_inner(&mut self) {
            self.shutdown.store(true, Ordering::Release);
            if let Some(handle) = self.accept_thread.take() {
                let _ = handle.join();
            }
            if let Err(err) = std::fs::remove_file(&self.path)
                && err.kind() != ErrorKind::NotFound
            {
                tracing::debug!(path = %self.path.display(), %err, "failed to unlink MCP socket");
            }
        }
    }

    impl Drop for UnixMcpBridgeServer {
        fn drop(&mut self) {
            self.stop_inner();
        }
    }

    fn accept_loop(
        listener: UnixListener,
        dispatcher: Arc<HostMcpDispatcher>,
        shutdown: Arc<AtomicBool>,
    ) {
        while !shutdown.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => {
                    if !peer_cred::same_user(&stream) {
                        tracing::warn!("rejected MCP Unix socket connection from mismatched UID");
                        continue;
                    }
                    let conn_dispatcher = Arc::clone(&dispatcher);
                    let conn_shutdown = Arc::clone(&shutdown);
                    let _ = std::thread::Builder::new()
                        .name("rubylight-mcp-conn".to_owned())
                        .spawn(move || serve_connection(stream, conn_dispatcher, conn_shutdown));
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => {
                    std::thread::sleep(ACCEPT_POLL_INTERVAL);
                }
                Err(err) => {
                    if !shutdown.load(Ordering::Acquire) {
                        tracing::warn!(%err, "MCP Unix socket accept failed");
                        std::thread::sleep(ACCEPT_POLL_INTERVAL);
                    }
                }
            }
        }
    }

    fn serve_connection(
        stream: UnixStream,
        dispatcher: Arc<HostMcpDispatcher>,
        shutdown: Arc<AtomicBool>,
    ) {
        let _ = stream.set_read_timeout(Some(CLIENT_IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(CLIENT_IO_TIMEOUT));
        let Ok(mut writer) = stream.try_clone() else {
            dispatcher.on_client_disconnect(unix_time_ms());
            return;
        };
        let mut reader = BufReader::new(stream);
        let mut buf = Vec::with_capacity(1024);

        while !shutdown.load(Ordering::Acquire) {
            buf.clear();
            match read_bounded_line(&mut reader, &mut buf, MAX_IPC_REQUEST_BYTES) {
                Ok(LineRead::Eof) => break,
                Ok(LineRead::Timeout) => continue,
                Ok(LineRead::TooLong) => {
                    let resp = McpIpcResponse::err(
                        0,
                        McpErrorCode::Invalid,
                        format!("request exceeds {MAX_IPC_REQUEST_BYTES} bytes"),
                    );
                    if let Ok(line) = serde_json::to_string(&resp)
                        && (writer.write_all(line.as_bytes()).is_err()
                            || writer.write_all(b"\n").is_err()
                            || writer.flush().is_err())
                    {
                        break;
                    }
                }
                Ok(LineRead::Line) => {
                    let trimmed = match std::str::from_utf8(&buf) {
                        Ok(s) => s.trim_end_matches(['\r', '\n']).trim(),
                        Err(_) => {
                            let resp = McpIpcResponse::err(
                                0,
                                McpErrorCode::Invalid,
                                "request must be valid UTF-8",
                            );
                            if let Ok(line) = serde_json::to_string(&resp)
                                && (writer.write_all(line.as_bytes()).is_err()
                                    || writer.write_all(b"\n").is_err()
                                    || writer.flush().is_err())
                            {
                                break;
                            }
                            continue;
                        }
                    };
                    if trimmed.is_empty() {
                        continue;
                    }
                    let reply = dispatcher.handle_json_line(trimmed, unix_time_ms());
                    if writer.write_all(reply.as_bytes()).is_err()
                        || writer.write_all(b"\n").is_err()
                        || writer.flush().is_err()
                    {
                        break;
                    }
                }
                Err(_) => break,
            }
        }

        dispatcher.on_client_disconnect(unix_time_ms());
    }

    enum LineRead {
        Line,
        Eof,
        Timeout,
        TooLong,
    }

    fn read_bounded_line<R: BufRead>(
        reader: &mut R,
        out: &mut Vec<u8>,
        max_bytes: usize,
    ) -> std::io::Result<LineRead> {
        let mut too_long = false;
        loop {
            let available = match reader.fill_buf() {
                Ok(bytes) => bytes,
                Err(err) if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if out.is_empty() && !too_long {
                        return Ok(LineRead::Timeout);
                    }
                    continue;
                }
                Err(err) if err.kind() == ErrorKind::Interrupted => continue,
                Err(err) => return Err(err),
            };
            if available.is_empty() {
                return if too_long {
                    Ok(LineRead::TooLong)
                } else if out.is_empty() {
                    Ok(LineRead::Eof)
                } else {
                    Ok(LineRead::Line)
                };
            }
            if let Some(pos) = available.iter().position(|&b| b == b'\n') {
                let take = pos + 1;
                if !too_long && out.len() + pos <= max_bytes {
                    out.extend_from_slice(&available[..take]);
                } else {
                    too_long = true;
                }
                reader.consume(take);
                return Ok(if too_long {
                    LineRead::TooLong
                } else {
                    LineRead::Line
                });
            }
            let len = available.len();
            if !too_long && out.len() + len <= max_bytes {
                out.extend_from_slice(available);
            } else {
                too_long = true;
            }
            reader.consume(len);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[derive(Default)]
    struct FakeBackendState {
        injected_mouse: Vec<MouseActionReq>,
        injected_text: Vec<String>,
        injected_hotkeys: Vec<Vec<String>>,
        released: Vec<HeldRelease>,
        clipboard: Option<String>,
        panic_calls: u64,
        faults: Vec<(DevFaultKind, Option<f64>)>,
        spectator_supported: bool,
        spectator_acquired: Vec<String>,
        spectator_released: Vec<String>,
        spectator_isolation_verified: Option<bool>,
        session_geometry_isolated: Option<bool>,
        bridge_info: Option<BridgeInfo>,
    }

    struct FakeBackend {
        state: Mutex<FakeBackendState>,
        seq: AtomicU64,
    }

    impl FakeBackend {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(FakeBackendState::default()),
                seq: AtomicU64::new(1),
            })
        }

        fn state(&self) -> MutexGuard<'_, FakeBackendState> {
            self.state.lock().unwrap()
        }
    }

    impl HostMcpBackend for FakeBackend {
        fn session_status(&self) -> (bool, String, Option<String>, DisplayGeometry) {
            let isolated = self.state().session_geometry_isolated.unwrap_or(true);
            (
                true,
                "work".to_owned(),
                Some("Desktop".to_owned()),
                DisplayGeometry {
                    stream_width: 1920,
                    stream_height: 1080,
                    logical_width: 1280,
                    logical_height: 720,
                    dpi_scale: 1.5,
                    display_id: isolated.then(|| "spectator-1".to_owned()),
                    spectator_isolated: isolated,
                },
            )
        }

        fn bridge_info(&self) -> Option<BridgeInfo> {
            self.state().bridge_info.clone()
        }

        fn request_spectator_display(&self) -> Result<SpectatorDisplayLeaseInfo, McpIpcError> {
            let mut st = self.state();
            if !st.spectator_supported {
                return Err(McpIpcError::new(
                    McpErrorCode::Unsupported,
                    "virtual display driver unavailable",
                ));
            }
            let id = format!("mcp-spec-{}", st.spectator_acquired.len() + 1);
            st.spectator_acquired.push(id.clone());
            Ok(SpectatorDisplayLeaseInfo {
                display_id: id,
                width: 1280,
                height: 720,
                dpi_scale_pct: 100,
                isolated: true,
            })
        }

        fn release_spectator_display(&self, display_id: &str) {
            self.state().spectator_released.push(display_id.to_owned());
        }

        fn spectator_isolation_verified(&self) -> Option<bool> {
            self.state().spectator_isolation_verified
        }

        fn capture_frame_rgba(&self) -> Result<(u32, u32, Vec<u8>, u64), McpIpcError> {
            let (w, h) = (4u32, 4u32);
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    rgba.extend_from_slice(&[(x * 60) as u8, (y * 60) as u8, 128, 255]);
                }
            }
            let seq = self.seq.fetch_add(1, Ordering::Relaxed);
            Ok((w, h, rgba, seq))
        }

        fn inject_mouse(
            &self,
            req: &MouseActionReq,
            _geom: &DisplayGeometry,
        ) -> Result<(), McpIpcError> {
            self.state().injected_mouse.push(req.clone());
            Ok(())
        }

        fn inject_text(&self, text: &str) -> Result<(), McpIpcError> {
            self.state().injected_text.push(text.to_owned());
            Ok(())
        }

        fn inject_hotkey(&self, keys: &[String]) -> Result<(), McpIpcError> {
            self.state().injected_hotkeys.push(keys.to_vec());
            Ok(())
        }

        fn release_held(&self, release: &HeldRelease) {
            self.state().released.push(release.clone());
        }

        fn clipboard_get(&self) -> Result<Option<String>, McpIpcError> {
            Ok(self.state().clipboard.clone())
        }

        fn clipboard_set(&self, text: &str) -> Result<(), McpIpcError> {
            self.state().clipboard = Some(text.to_owned());
            Ok(())
        }

        fn on_panic_kill_switch(&self) {
            self.state().panic_calls += 1;
        }

        fn telemetry(&self) -> TelemetrySnapshot {
            TelemetrySnapshot {
                frames: 42,
                packets: 120,
                bytes: 90_000,
                idr_requests: 1,
                frames_lost_on_send: 0,
                frames_replaced: 0,
                fps: 60.0,
                capture_ms: 1.0,
                encode_ms: 2.0,
                network_ms: 0.5,
                decode_ms: 1.2,
                present_ms: 0.4,
                pacing_variance_ms: 0.1,
                jitter_buffer_ms: 2.0,
                packet_loss_pct: 0.0,
                bitrate_kbps: 20_000,
                codec: "hevc".to_owned(),
                chroma_444: true,
                hdr: false,
                mcp_idle_overhead_us: 0,
            }
        }

        fn logs(
            &self,
            _level: Option<&str>,
            _target_prefix: Option<&str>,
            limit: usize,
        ) -> Vec<DevLogEntry> {
            let entry = DevLogEntry {
                timestamp_ms: 123,
                level: "INFO".to_owned(),
                target: "butterpollo_session".to_owned(),
                message: "ready".to_owned(),
            };
            if limit == 0 { Vec::new() } else { vec![entry] }
        }

        fn dev_config(
            &self,
            action: DevConfigAction,
            patch: Option<&serde_json::Value>,
            profile: Option<&str>,
        ) -> Result<serde_json::Value, McpIpcError> {
            Ok(serde_json::json!({
                "action": format!("{action:?}"),
                "patch": patch,
                "profile": profile,
            }))
        }

        fn dev_fault_inject(
            &self,
            kind: DevFaultKind,
            value: Option<f64>,
        ) -> Result<String, McpIpcError> {
            self.state().faults.push((kind, value));
            Ok(format!("injected {kind:?}"))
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

    fn req(id: u64, profile: McpProfile, op: McpOp) -> McpIpcRequest {
        McpIpcRequest {
            id,
            version: IPC_PROTOCOL_VERSION,
            profile,
            op,
        }
    }

    fn enabled_cfg(require_approval: bool, max_per_sec: u32) -> AgentGuardConfig {
        AgentGuardConfig {
            enabled: true,
            require_session_approval: require_approval,
            max_actions_per_sec: max_per_sec,
            ..AgentGuardConfig::default()
        }
    }

    #[test]
    fn disabled_by_default_rejects_control_and_dev_ops() {
        let backend = FakeBackend::new();
        let dispatcher = HostMcpDispatcher::disabled(backend);

        let r1 = dispatcher.handle_request(
            req(
                1,
                McpProfile::ComputerUse,
                McpOp::AgentControl {
                    action: AgentControlAction::RequestControl,
                    reason: Some("test".to_owned()),
                    limit: None,
                },
            ),
            10,
        );
        assert!(!r1.ok);
        assert_eq!(r1.error.unwrap().code, McpErrorCode::Disabled);

        let r2 = dispatcher.handle_request(
            req(
                2,
                McpProfile::ComputerUse,
                McpOp::KeyboardType {
                    text: "hi".to_owned(),
                },
            ),
            11,
        );
        assert!(!r2.ok);
        assert_eq!(r2.error.unwrap().code, McpErrorCode::Disabled);

        let r3 = dispatcher.handle_request(req(3, McpProfile::Dev, McpOp::DevTelemetry), 12);
        assert!(!r3.ok);
        assert_eq!(r3.error.unwrap().code, McpErrorCode::Disabled);
        assert_eq!(dispatcher.hud_snapshot(12).state, AgentState::Disabled);
    }

    #[test]
    fn approval_flow_hitl_preemption_and_cooldown() {
        let backend = FakeBackend::new();
        let dispatcher = HostMcpDispatcher::new(enabled_cfg(true, 10), backend.clone(), false);

        let req_ctrl = dispatcher.handle_request(
            req(
                1,
                McpProfile::ComputerUse,
                McpOp::AgentControl {
                    action: AgentControlAction::RequestControl,
                    reason: Some("assist".to_owned()),
                    limit: None,
                },
            ),
            100,
        );
        assert!(req_ctrl.ok);
        assert!(matches!(
            req_ctrl.result,
            Some(McpResult::AgentControl {
                state: AgentState::AwaitingApproval,
                ..
            })
        ));

        let blocked = dispatcher.handle_request(
            req(
                2,
                McpProfile::ComputerUse,
                McpOp::KeyboardType {
                    text: "early".to_owned(),
                },
            ),
            101,
        );
        assert_eq!(blocked.error.unwrap().code, McpErrorCode::AwaitingApproval);

        assert_eq!(dispatcher.approve_session(110).unwrap(), AgentState::Active);
        let down = dispatcher.handle_request(
            req(
                3,
                McpProfile::ComputerUse,
                McpOp::MouseAction(MouseActionReq {
                    kind: MouseActionKind::Down,
                    x: Some(100.0),
                    y: Some(200.0),
                    to_x: None,
                    to_y: None,
                    button: Some(MouseButton::Left),
                    scroll_x: 0,
                    scroll_y: 0,
                }),
            ),
            120,
        );
        assert!(down.ok);

        // Human input preempts immediately and releases held left button.
        let held = dispatcher
            .note_human_input(150)
            .expect("must preempt active agent");
        assert_eq!(held.buttons, vec![MouseButton::Left]);
        assert_eq!(backend.state().released.len(), 1);
        assert_eq!(dispatcher.hud_snapshot(150).state, AgentState::HumanPaused);

        let preempted = dispatcher.handle_request(
            req(
                4,
                McpProfile::ComputerUse,
                McpOp::KeyboardType {
                    text: "nope".to_owned(),
                },
            ),
            200,
        );
        assert_eq!(preempted.error.unwrap().code, McpErrorCode::Preempted);
        assert!(backend.state().injected_text.is_empty());

        // After 5s cooldown, state returns to Idle (not Active).
        assert_eq!(dispatcher.hud_snapshot(5_150).state, AgentState::Idle);
    }

    #[test]
    fn panic_kill_switch_triggers_backend_hook_and_releases_held_inputs() {
        let backend = FakeBackend::new();
        let dispatcher = HostMcpDispatcher::new(enabled_cfg(false, 10), backend.clone(), false);

        assert!(
            dispatcher
                .handle_request(
                    req(
                        1,
                        McpProfile::ComputerUse,
                        McpOp::AgentControl {
                            action: AgentControlAction::RequestControl,
                            reason: None,
                            limit: None,
                        },
                    ),
                    0,
                )
                .ok
        );
        assert!(
            dispatcher
                .handle_request(
                    req(
                        2,
                        McpProfile::ComputerUse,
                        McpOp::MouseAction(MouseActionReq {
                            kind: MouseActionKind::Down,
                            x: Some(10.0),
                            y: Some(20.0),
                            to_x: None,
                            to_y: None,
                            button: Some(MouseButton::Right),
                            scroll_x: 0,
                            scroll_y: 0,
                        }),
                    ),
                    10,
                )
                .ok
        );

        let held = dispatcher.trigger_panic_kill_switch(20);
        assert_eq!(held.buttons, vec![MouseButton::Right]);
        assert_eq!(backend.state().panic_calls, 1);
        assert_eq!(backend.state().released.len(), 1);
        assert_eq!(dispatcher.hud_snapshot(20).state, AgentState::Killed);

        let after_kill = dispatcher.handle_request(
            req(
                3,
                McpProfile::ComputerUse,
                McpOp::KeyboardType {
                    text: "blocked".to_owned(),
                },
            ),
            25,
        );
        assert_eq!(after_kill.error.unwrap().code, McpErrorCode::KillSwitch);

        dispatcher.reset_kill_switch();
        assert_eq!(dispatcher.hud_snapshot(30).state, AgentState::Idle);
    }

    #[test]
    fn rate_limit_clipboard_redaction_and_watchdog_release() {
        let backend = FakeBackend::new();
        let dispatcher = HostMcpDispatcher::new(enabled_cfg(false, 2), backend.clone(), false);

        assert!(
            dispatcher
                .handle_request(
                    req(
                        1,
                        McpProfile::ComputerUse,
                        McpOp::AgentControl {
                            action: AgentControlAction::RequestControl,
                            reason: None,
                            limit: None,
                        },
                    ),
                    100,
                )
                .ok
        );

        let secret = "super-secret-token";
        assert!(
            dispatcher
                .handle_request(
                    req(
                        2,
                        McpProfile::ComputerUse,
                        McpOp::ClipboardSet {
                            text: secret.to_owned(),
                        },
                    ),
                    110,
                )
                .ok
        );
        assert!(
            dispatcher
                .handle_request(
                    req(
                        3,
                        McpProfile::ComputerUse,
                        McpOp::MouseAction(MouseActionReq {
                            kind: MouseActionKind::Down,
                            x: Some(50.0),
                            y: Some(50.0),
                            to_x: None,
                            to_y: None,
                            button: Some(MouseButton::Middle),
                            scroll_x: 0,
                            scroll_y: 0,
                        }),
                    ),
                    120,
                )
                .ok
        );
        // Third action inside 1s window hits rate limit (max 2/s).
        let limited = dispatcher.handle_request(
            req(
                4,
                McpProfile::ComputerUse,
                McpOp::KeyboardType {
                    text: "x".to_owned(),
                },
            ),
            130,
        );
        assert_eq!(limited.error.unwrap().code, McpErrorCode::RateLimited);

        // Audit tail must never contain plaintext clipboard secret.
        let hud = dispatcher.hud_snapshot(140);
        for entry in &hud.recent_actions {
            assert!(!entry.summary.contains(secret));
        }
        assert!(
            hud.recent_actions
                .iter()
                .any(|e| e.tool == "clipboard_set" && e.summary == "<redacted 18 bytes>")
        );

        // Stuck-key watchdog releases held button after 5s idle.
        let released = dispatcher.sweep_watchdog(5_200);
        assert_eq!(released.buttons, vec![MouseButton::Middle]);
        assert_eq!(backend.state().released.len(), 1);
    }

    #[test]
    fn dev_gating_enforces_flag_and_profile_separation() {
        let backend = FakeBackend::new();
        let prod = HostMcpDispatcher::new(enabled_cfg(false, 10), backend.clone(), false);
        let denied = prod.handle_request(req(1, McpProfile::Dev, McpOp::DevTelemetry), 0);
        assert_eq!(denied.error.unwrap().code, McpErrorCode::Disabled);

        let dev = HostMcpDispatcher::new(enabled_cfg(false, 10), backend.clone(), true);
        let wrong_profile =
            dev.handle_request(req(2, McpProfile::ComputerUse, McpOp::DevTelemetry), 0);
        assert_eq!(wrong_profile.error.unwrap().code, McpErrorCode::Unsupported);

        let ok = dev.handle_request(req(3, McpProfile::Dev, McpOp::DevTelemetry), 0);
        assert!(ok.ok);
        assert!(matches!(ok.result, Some(McpResult::DevTelemetry(t)) if t.frames == 42));

        let watchdogs = dev.handle_request(req(4, McpProfile::Dev, McpOp::DevWatchdogs), 0);
        assert!(watchdogs.ok);
        let fault = dev.handle_request(
            req(
                5,
                McpProfile::Dev,
                McpOp::DevFaultInject {
                    kind: DevFaultKind::PacketLossPct,
                    value: Some(1.5),
                    duration_ms: None,
                },
            ),
            0,
        );
        assert!(fault.ok);
        assert_eq!(backend.state().faults.len(), 1);
    }

    #[test]
    fn screen_capture_supports_png_raw_crop_and_downscale() {
        let backend = FakeBackend::new();
        let dispatcher = HostMcpDispatcher::new(enabled_cfg(false, 10), backend, false);
        assert!(
            dispatcher
                .handle_request(
                    req(
                        1,
                        McpProfile::ComputerUse,
                        McpOp::AgentControl {
                            action: AgentControlAction::RequestControl,
                            reason: None,
                            limit: None,
                        },
                    ),
                    0,
                )
                .ok
        );

        let png_resp = dispatcher.handle_request(
            req(
                2,
                McpProfile::ComputerUse,
                McpOp::ScreenCapture {
                    crop: Some(CaptureCrop {
                        x: 1,
                        y: 1,
                        width: 2,
                        height: 2,
                    }),
                    max_width: None,
                    max_height: None,
                    format: Some(CaptureFormat::Png),
                    quality: None,
                    raw_rgba: false,
                },
            ),
            10,
        );
        assert!(png_resp.ok);
        match png_resp.result.unwrap() {
            McpResult::ScreenCapture(cap) => {
                assert_eq!((cap.width, cap.height), (2, 2));
                assert_eq!(cap.format, Some(CaptureFormat::Png));
                assert!(cap.encoded_base64.is_some());
                assert!(cap.rgba_base64.is_none());
            }
            other => panic!("unexpected result: {other:?}"),
        }

        let raw_resp = dispatcher.handle_request(
            req(
                3,
                McpProfile::ComputerUse,
                McpOp::ScreenCapture {
                    crop: None,
                    max_width: Some(2),
                    max_height: Some(2),
                    format: None,
                    quality: None,
                    raw_rgba: true,
                },
            ),
            20,
        );
        assert!(raw_resp.ok);
        match raw_resp.result.unwrap() {
            McpResult::ScreenCapture(cap) => {
                assert_eq!((cap.width, cap.height), (2, 2));
                assert!(cap.rgba_base64.is_some());
            }
            other => panic!("unexpected result: {other:?}"),
        }

        let bad_fmt = dispatcher.handle_request(
            req(
                4,
                McpProfile::ComputerUse,
                McpOp::ScreenCapture {
                    crop: None,
                    max_width: None,
                    max_height: None,
                    format: Some(CaptureFormat::Webp),
                    quality: None,
                    raw_rgba: false,
                },
            ),
            30,
        );
        assert_eq!(bad_fmt.error.unwrap().code, McpErrorCode::Unsupported);
    }

    #[cfg(unix)]
    #[test]
    fn unix_bridge_round_trip_and_abrupt_disconnect_releases_held_inputs() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::net::UnixStream;
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let socket_path = dir.path().join("mcp-private").join("mcp.sock");
        let backend = FakeBackend::new();
        let dispatcher = Arc::new(HostMcpDispatcher::new(
            enabled_cfg(false, 10),
            backend.clone(),
            true,
        ));
        let server = UnixMcpBridgeServer::bind(&socket_path, dispatcher.clone()).unwrap();

        let send_recv = |stream: &mut UnixStream, r: &McpIpcRequest| -> McpIpcResponse {
            let line = serde_json::to_string(r).unwrap();
            stream.write_all(line.as_bytes()).unwrap();
            stream.write_all(b"\n").unwrap();
            stream.flush().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut out = String::new();
            reader.read_line(&mut out).unwrap();
            serde_json::from_str(&out).unwrap()
        };

        {
            let mut client = UnixStream::connect(server.path()).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();

            let r1 = send_recv(
                &mut client,
                &req(
                    1,
                    McpProfile::ComputerUse,
                    McpOp::AgentControl {
                        action: AgentControlAction::RequestControl,
                        reason: Some("unix e2e".to_owned()),
                        limit: None,
                    },
                ),
            );
            assert!(r1.ok);

            let r2 = send_recv(
                &mut client,
                &req(
                    2,
                    McpProfile::ComputerUse,
                    McpOp::MouseAction(MouseActionReq {
                        kind: MouseActionKind::Down,
                        x: Some(25.0),
                        y: Some(25.0),
                        to_x: None,
                        to_y: None,
                        button: Some(MouseButton::Left),
                        scroll_x: 0,
                        scroll_y: 0,
                    }),
                ),
            );
            assert!(r2.ok);
            assert_eq!(
                dispatcher.hud_snapshot(unix_time_ms()).state,
                AgentState::Active
            );

            let r3 = send_recv(&mut client, &req(3, McpProfile::Dev, McpOp::DevTelemetry));
            assert!(r3.ok);
            assert!(matches!(r3.result, Some(McpResult::DevTelemetry(t)) if t.frames == 42));

            let bad_ver = send_recv(
                &mut client,
                &McpIpcRequest {
                    id: 4,
                    version: 999,
                    profile: McpProfile::ComputerUse,
                    op: McpOp::SessionStatus,
                },
            );
            assert!(!bad_ver.ok);
            assert_eq!(bad_ver.error.unwrap().code, McpErrorCode::Unsupported);

            // Drop client abruptly without ReleaseControl.
        }

        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if !backend.state().released.is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(backend.state().released.len(), 1);
        assert_eq!(backend.state().released[0].buttons, vec![MouseButton::Left]);
        assert_eq!(
            dispatcher.hud_snapshot(unix_time_ms()).state,
            AgentState::Idle
        );

        server.shutdown();
        assert!(!socket_path.exists());
    }

    #[cfg(unix)]
    #[test]
    fn unix_bridge_enforces_disabled_dev_and_private_dir_mode() {
        use std::io::{BufRead, BufReader, Write};
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixStream;

        let dir = tempfile::tempdir().unwrap();
        let private_dir = dir.path().join("sockdir");
        let socket_path = private_dir.join("mcp.sock");
        let backend = FakeBackend::new();
        let dispatcher = Arc::new(HostMcpDispatcher::disabled(backend));
        let server = UnixMcpBridgeServer::bind(&socket_path, dispatcher).unwrap();

        let dir_mode = std::fs::metadata(&private_dir)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        let sock_mode = std::fs::metadata(&socket_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
        assert_eq!(sock_mode, 0o600);

        let mut client = UnixStream::connect(server.path()).unwrap();
        let line = serde_json::to_string(&req(1, McpProfile::Dev, McpOp::DevTelemetry)).unwrap();
        client.write_all(line.as_bytes()).unwrap();
        client.write_all(b"\n").unwrap();
        client.flush().unwrap();
        let mut resp_line = String::new();
        BufReader::new(&client).read_line(&mut resp_line).unwrap();
        let resp: McpIpcResponse = serde_json::from_str(&resp_line).unwrap();
        assert!(!resp.ok);
        assert_eq!(resp.error.unwrap().code, McpErrorCode::Disabled);

        drop(server);
        assert!(!socket_path.exists());
    }

    #[test]
    fn spectator_display_lease_is_honest_and_released_on_stop() {
        let backend = FakeBackend::new();

        // Disabled config rejects selection before touching backend.
        let disabled = HostMcpDispatcher::disabled(backend.clone());
        let resp = disabled.handle_request(
            req(
                1,
                McpProfile::ComputerUse,
                McpOp::AgentControl {
                    action: AgentControlAction::SelectSpectatorDisplay,
                    reason: None,
                    limit: None,
                },
            ),
            0,
        );
        assert_eq!(resp.error.unwrap().code, McpErrorCode::Disabled);
        assert!(backend.state().spectator_acquired.is_empty());

        // Enabled with prefer_spectator_virtual_display = false rejects honestly.
        let mut no_spec = enabled_cfg(false, 10);
        no_spec.prefer_spectator_virtual_display = false;
        let disp_no_spec = HostMcpDispatcher::new(no_spec, backend.clone(), false);
        let resp = disp_no_spec.handle_request(
            req(
                2,
                McpProfile::ComputerUse,
                McpOp::AgentControl {
                    action: AgentControlAction::SelectSpectatorDisplay,
                    reason: None,
                    limit: None,
                },
            ),
            10,
        );
        assert_eq!(resp.error.unwrap().code, McpErrorCode::Disabled);

        // Backend without virtual display driver returns Unsupported (never fakes isolation).
        let disp = HostMcpDispatcher::new(enabled_cfg(false, 10), backend.clone(), false);
        let resp = disp.handle_request(
            req(
                3,
                McpProfile::ComputerUse,
                McpOp::AgentControl {
                    action: AgentControlAction::SelectSpectatorDisplay,
                    reason: None,
                    limit: None,
                },
            ),
            20,
        );
        assert_eq!(resp.error.unwrap().code, McpErrorCode::Unsupported);
        assert!(disp.active_spectator_display_id().is_none());

        // When driver is available, lease is acquired, reflected in session_status, and released on kill/release/disconnect.
        backend.state().spectator_supported = true;
        let acquired = disp.handle_request(
            req(
                4,
                McpProfile::ComputerUse,
                McpOp::AgentControl {
                    action: AgentControlAction::SelectSpectatorDisplay,
                    reason: None,
                    limit: None,
                },
            ),
            30,
        );
        assert!(acquired.ok);
        let Some(McpResult::AgentControl {
            spectator_display_id: Some(id),
            ..
        }) = acquired.result
        else {
            panic!("expected spectator_display_id");
        };
        assert_eq!(id, "mcp-spec-1");
        assert_eq!(
            disp.active_spectator_display_id().as_deref(),
            Some("mcp-spec-1")
        );

        let status = disp.handle_request(req(5, McpProfile::ComputerUse, McpOp::SessionStatus), 31);
        match status.result.unwrap() {
            McpResult::SessionStatus(s) => {
                assert!(s.geometry.spectator_isolated);
                assert_eq!(s.geometry.display_id.as_deref(), Some("mcp-spec-1"));
            }
            other => panic!("unexpected result: {other:?}"),
        }

        disp.trigger_panic_kill_switch(40);
        assert!(disp.active_spectator_display_id().is_none());
        assert_eq!(backend.state().spectator_released, vec!["mcp-spec-1"]);

        // Re-acquire after kill switch reset, then verify disconnect releases it.
        disp.reset_kill_switch();
        let acquired2 = disp.handle_request(
            req(
                6,
                McpProfile::ComputerUse,
                McpOp::AgentControl {
                    action: AgentControlAction::SelectSpectatorDisplay,
                    reason: None,
                    limit: None,
                },
            ),
            50,
        );
        assert!(acquired2.ok);
        assert_eq!(
            disp.active_spectator_display_id().as_deref(),
            Some("mcp-spec-2")
        );
        disp.on_client_disconnect(60);
        assert!(disp.active_spectator_display_id().is_none());
        assert_eq!(
            backend.state().spectator_released,
            vec!["mcp-spec-1", "mcp-spec-2"]
        );
    }

    #[test]
    fn handle_json_line_includes_bridge_info_on_session_status() {
        let backend = FakeBackend::new();
        backend.state().bridge_info = Some(BridgeInfo {
            target: McpTarget::Host,
            version: "8.0.0".to_owned(),
            build_sha: Some("deadbeef".to_owned()),
            run_id: None,
            session_id: Some("sess-1".to_owned()),
            capabilities: vec!["session_status".to_owned(), "agent_control".to_owned()],
            effective_guard_config: None,
            endpoint: "/tmp/test.sock".to_owned(),
        });
        let disp = HostMcpDispatcher::new(enabled_cfg(true, 12), backend, false);
        let line =
            serde_json::to_string(&req(7, McpProfile::ComputerUse, McpOp::SessionStatus)).unwrap();
        let raw_out = disp.handle_json_line(&line, 100);
        let val: serde_json::Value = serde_json::from_str(&raw_out).unwrap();
        assert_eq!(val["ok"], serde_json::json!(true));
        let info = &val["result"]["bridge_info"];
        assert_eq!(info["target"], serde_json::json!("host"));
        assert_eq!(info["version"], serde_json::json!("8.0.0"));
        assert_eq!(info["endpoint"], serde_json::json!("/tmp/test.sock"));
        assert_eq!(
            info["effective_guard_config"]["max_actions_per_sec"],
            serde_json::json!(12)
        );
    }

    #[test]
    fn ipc_dispatch_rejects_human_only_approve_deny_and_reset_kill_while_local_methods_succeed() {
        let backend = FakeBackend::new();
        let disp = HostMcpDispatcher::new(enabled_cfg(true, 10), backend.clone(), false);

        // Request control -> AwaitingApproval.
        let req_ctrl = disp.handle_request(
            req(
                1,
                McpProfile::ComputerUse,
                McpOp::AgentControl {
                    action: AgentControlAction::RequestControl,
                    reason: Some("assist".to_owned()),
                    limit: None,
                },
            ),
            100,
        );
        assert!(req_ctrl.ok);
        assert_eq!(disp.hud_snapshot(100).state, AgentState::AwaitingApproval);

        // IPC ApproveSession MUST be refused and leave state untouched.
        let ipc_approve = disp.handle_request(
            req(
                2,
                McpProfile::ComputerUse,
                McpOp::AgentControl {
                    action: AgentControlAction::ApproveSession,
                    reason: None,
                    limit: None,
                },
            ),
            105,
        );
        assert!(!ipc_approve.ok);
        let err = ipc_approve.error.expect("IPC approve must fail");
        assert_eq!(err.code, McpErrorCode::Unsupported);
        assert!(err.message.contains("local UI actions"), "{}", err.message);
        assert_eq!(disp.hud_snapshot(105).state, AgentState::AwaitingApproval);

        // IPC DenySession MUST also be refused over raw JSON line dispatch.
        let deny_line = serde_json::to_string(&req(
            3,
            McpProfile::ComputerUse,
            McpOp::AgentControl {
                action: AgentControlAction::DenySession,
                reason: None,
                limit: None,
            },
        ))
        .unwrap();
        let deny_val: serde_json::Value =
            serde_json::from_str(&disp.handle_json_line(&deny_line, 106)).unwrap();
        assert_eq!(deny_val["ok"], serde_json::json!(false));
        assert_eq!(deny_val["error"]["code"], serde_json::json!("unsupported"));
        assert_eq!(disp.hud_snapshot(106).state, AgentState::AwaitingApproval);

        // Trusted local approval succeeds and activates agent control.
        assert_eq!(disp.approve_local(110).unwrap(), AgentState::Active);
        assert_eq!(disp.hud_snapshot(110).state, AgentState::Active);

        // Acquire a spectator lease and hold a button, then verify trusted local denial releases both.
        assert!(
            disp.handle_request(
                req(
                    4,
                    McpProfile::ComputerUse,
                    McpOp::MouseAction(MouseActionReq {
                        kind: MouseActionKind::Down,
                        x: Some(25.0),
                        y: Some(25.0),
                        to_x: None,
                        to_y: None,
                        button: Some(MouseButton::Left),
                        scroll_x: 0,
                        scroll_y: 0,
                    }),
                ),
                115,
            )
            .ok
        );
        let held = disp.deny_local(120);
        assert_eq!(held.buttons, vec![MouseButton::Left]);
        assert_eq!(disp.hud_snapshot(120).state, AgentState::Idle);

        // Trigger panic kill switch; IPC ResetKillSwitch MUST be refused and leave Killed.
        let _ = disp.trigger_panic_kill_switch(130);
        assert_eq!(disp.hud_snapshot(130).state, AgentState::Killed);
        let ipc_reset = disp.handle_request(
            req(
                5,
                McpProfile::ComputerUse,
                McpOp::AgentControl {
                    action: AgentControlAction::ResetKillSwitch,
                    reason: None,
                    limit: None,
                },
            ),
            135,
        );
        assert!(!ipc_reset.ok);
        let reset_err = ipc_reset.error.expect("IPC reset kill must fail");
        assert_eq!(reset_err.code, McpErrorCode::Unsupported);
        assert!(
            reset_err.message.contains("local UI actions"),
            "{}",
            reset_err.message
        );
        assert_eq!(disp.hud_snapshot(135).state, AgentState::Killed);

        // Trusted local kill-switch reset succeeds.
        disp.reset_kill_local();
        assert_eq!(disp.hud_snapshot(140).state, AgentState::Idle);
    }

    #[test]
    fn spectator_isolation_invalidation_on_recovery_failure_and_restoration() {
        let backend = FakeBackend::new();
        backend.state().spectator_supported = true;
        backend.state().spectator_isolation_verified = Some(true);
        let disp = HostMcpDispatcher::new(enabled_cfg(false, 10), backend.clone(), false);

        // Acquire verified spectator lease.
        let acquired = disp.handle_request(
            req(
                1,
                McpProfile::ComputerUse,
                McpOp::AgentControl {
                    action: AgentControlAction::SelectSpectatorDisplay,
                    reason: None,
                    limit: None,
                },
            ),
            10,
        );
        assert!(acquired.ok);
        assert_eq!(
            disp.active_spectator_display_id().as_deref(),
            Some("mcp-spec-1")
        );

        let check_status = |id, ts| match disp
            .handle_request(req(id, McpProfile::ComputerUse, McpOp::SessionStatus), ts)
            .result
            .unwrap()
        {
            McpResult::SessionStatus(s) => s.geometry,
            other => panic!("unexpected result: {other:?}"),
        };

        // Initially verified -> spectator_isolated is true with leased display_id.
        let initial = check_status(2, 11);
        assert!(initial.spectator_isolated);
        assert_eq!(initial.display_id.as_deref(), Some("mcp-spec-1"));

        // Backend topology recovery fails -> dispatcher must NOT force spectator_isolated = true.
        backend.state().spectator_isolation_verified = Some(false);
        let failed = check_status(3, 12);
        assert!(!failed.spectator_isolated);
        assert_eq!(failed.display_id, None);
        // Lease handle remains tracked so teardown/disconnect still cleans it up.
        assert_eq!(
            disp.active_spectator_display_id().as_deref(),
            Some("mcp-spec-1")
        );

        // Subsequent verified recovery restores spectator_isolated = true.
        backend.state().spectator_isolation_verified = Some(true);
        let restored = check_status(4, 13);
        assert!(restored.spectator_isolated);
        assert_eq!(restored.display_id.as_deref(), Some("mcp-spec-1"));

        // Even when a backend omits spectator_isolation_verified (None), a false
        // geometry.spectator_isolated from session_status() clears spectator_isolated.
        backend.state().spectator_isolation_verified = None;
        backend.state().session_geometry_isolated = Some(false);
        let fallback_failed = check_status(5, 14);
        assert!(!fallback_failed.spectator_isolated);
        assert_eq!(fallback_failed.display_id, None);

        backend.state().session_geometry_isolated = Some(true);
        let fallback_restored = check_status(6, 15);
        assert!(fallback_restored.spectator_isolated);
        assert_eq!(fallback_restored.display_id.as_deref(), Some("mcp-spec-1"));
    }
}
