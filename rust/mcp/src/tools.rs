//! MCP tool definitions and `ServerHandler` implementation for `rubylight-mcp`.
//!
//! Profile A (`computer-use`, 9 tools) is always registered.
//! Profile B (`diagnostics`, 6 `dev_*` tools) is registered ONLY when `--dev`
//! is enabled at server construction time, keeping the default tool list
//! minimal and free of diagnostic/process-control surfaces.

use std::sync::Arc;
use std::time::{Duration, Instant};

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock, ServerCapabilities, ServerConfig};
use rmcp::{ErrorData, ServerHandler, tool, tool_handler, tool_router};
use rubylight_native_api::mcp_ipc::{
    AgentControlAction as WireAgentControlAction, CaptureCrop, CaptureFormat as WireCaptureFormat,
    DevConfigAction as WireDevConfigAction, DevFaultKind as WireDevFaultKind, FrameCaptureResult,
    McpOp, McpProfile, McpResult, MouseActionKind as WireMouseActionKind, MouseActionReq,
    MouseButton as WireMouseButton,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::image_util::{
    DecodedFrame, crop_and_resize, decode_capture_to_rgba, encode_image, pixel_diff_pct,
};
use crate::ipc::McpIpcClient;
use crate::process::{ManagedProcess, ProcessAction, execute_process_action};

/// Default timeout for `wait_for_visual_change` (5 s).
const DEFAULT_WAIT_TIMEOUT_MS: u64 = 5_000;
/// Hard maximum timeout for `wait_for_visual_change` (30 s).
const MAX_WAIT_TIMEOUT_MS: u64 = 30_000;
/// Default minimum pixel-delta percentage for `wait_for_visual_change`.
const DEFAULT_MIN_DIFF_PCT: f64 = 0.5;
/// Polling interval for `wait_for_visual_change`.
const WAIT_POLL_INTERVAL: Duration = Duration::from_millis(75);
/// Maximum number of log entries returned by `dev_logs`.
const MAX_DEV_LOGS_LIMIT: usize = 500;
/// Maximum number of audit entries returned by `agent_control(audit_tail)`.
const MAX_AUDIT_TAIL_LIMIT: usize = 64;

/// Dual-mode MCP server handler wrapping a shared localhost IPC client.
#[derive(Clone)]
pub struct RubylightMcpServer {
    ipc: Arc<McpIpcClient>,
    dev_enabled: bool,
    last_frame: Arc<Mutex<Option<DecodedFrame>>>,
    tool_router: ToolRouter<Self>,
}

impl RubylightMcpServer {
    /// Creates a new MCP server handler.
    ///
    /// When `dev_enabled` is `false`, ONLY the 9 Computer Use tools are added
    /// to the router (zero `dev_*` tools are registered, listed, or callable).
    pub fn new(ipc: Arc<McpIpcClient>, dev_enabled: bool) -> Self {
        let tool_router = if dev_enabled {
            Self::computer_use_router() + Self::dev_router()
        } else {
            Self::computer_use_router()
        };
        Self {
            ipc,
            dev_enabled,
            last_frame: Arc::new(Mutex::new(None)),
            tool_router,
        }
    }

    /// Returns the list of currently registered tool names.
    pub fn registered_tool_names(&self) -> Vec<String> {
        self.tool_router
            .list_all()
            .into_iter()
            .map(|t| t.name.into_owned())
            .collect()
    }

    async fn capture_raw_frame(&self) -> Result<(FrameCaptureResult, DecodedFrame), String> {
        let result = self
            .ipc
            .call(
                McpProfile::ComputerUse,
                McpOp::ScreenCapture {
                    crop: None,
                    max_width: None,
                    max_height: None,
                    format: None,
                    quality: None,
                    raw_rgba: true,
                },
            )
            .await
            .map_err(|err| err.to_string())?;

        let McpResult::ScreenCapture(capture) = result else {
            return Err("unexpected IPC response variant for screen_capture".to_owned());
        };
        let decoded = decode_capture_to_rgba(&capture)?;
        *self.last_frame.lock().await = Some(decoded.clone());
        Ok((capture, decoded))
    }
}

/// Supported image output formats for frame capture tools.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageFormat {
    /// Lossless WebP (default).
    #[default]
    Webp,
    /// Lossy JPEG (quality 85).
    Jpeg,
    /// Lossless PNG.
    Png,
}

impl From<ImageFormat> for WireCaptureFormat {
    fn from(value: ImageFormat) -> Self {
        match value {
            ImageFormat::Webp => Self::Webp,
            ImageFormat::Jpeg => Self::Jpeg,
            ImageFormat::Png => Self::Png,
        }
    }
}

/// Sub-rectangle in physical stream pixels.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
pub struct RegionRect {
    /// Left offset in stream pixels.
    pub x: u32,
    /// Top offset in stream pixels.
    pub y: u32,
    /// Width in stream pixels (must be > 0).
    pub width: u32,
    /// Height in stream pixels (must be > 0).
    pub height: u32,
}

impl From<RegionRect> for CaptureCrop {
    fn from(r: RegionRect) -> Self {
        Self {
            x: r.x,
            y: r.y,
            width: r.width,
            height: r.height,
        }
    }
}

/// Parameters for `screen_capture`.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct ScreenCaptureParams {
    /// Optional aspect-preserving maximum output width in pixels.
    pub max_width: Option<u32>,
    /// Output image format (`webp`, `jpeg`, or `png`). Defaults to `webp`.
    pub format: Option<ImageFormat>,
    /// Optional crop rectangle in physical stream pixels.
    pub crop: Option<RegionRect>,
}

/// Parameters for `wait_for_visual_change`.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct WaitForVisualChangeParams {
    /// Optional frame hash returned by a previous `screen_capture` or wait call.
    pub since_hash: Option<u64>,
    /// Maximum wait duration in milliseconds (default 5000, capped at 30000).
    pub timeout_ms: Option<u64>,
    /// Minimum percentage of changed pixels (`0.0..=100.0`, default 0.5).
    pub min_diff_pct: Option<f64>,
    /// Optional region in stream pixels to inspect for changes.
    pub region: Option<RegionRect>,
    /// Output image format when returning an updated frame (`webp` default).
    pub format: Option<ImageFormat>,
    /// Optional aspect-preserving maximum width for the returned image.
    pub max_width: Option<u32>,
}

/// Supported mouse action kinds.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MouseActionKindParam {
    Move,
    Click,
    DoubleClick,
    RightClick,
    Down,
    Up,
    Drag,
    Scroll,
}

impl From<MouseActionKindParam> for WireMouseActionKind {
    fn from(kind: MouseActionKindParam) -> Self {
        match kind {
            MouseActionKindParam::Move => Self::Move,
            MouseActionKindParam::Click => Self::Click,
            MouseActionKindParam::DoubleClick => Self::DoubleClick,
            MouseActionKindParam::RightClick => Self::RightClick,
            MouseActionKindParam::Down => Self::Down,
            MouseActionKindParam::Up => Self::Up,
            MouseActionKindParam::Drag => Self::Drag,
            MouseActionKindParam::Scroll => Self::Scroll,
        }
    }
}

/// Supported mouse button identifiers.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MouseButtonParam {
    Left,
    Right,
    Middle,
    X1,
    X2,
}

impl From<MouseButtonParam> for WireMouseButton {
    fn from(btn: MouseButtonParam) -> Self {
        match btn {
            MouseButtonParam::Left => Self::Left,
            MouseButtonParam::Right => Self::Right,
            MouseButtonParam::Middle => Self::Middle,
            MouseButtonParam::X1 => Self::X1,
            MouseButtonParam::X2 => Self::X2,
        }
    }
}

/// Parameters for `mouse_action`.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct MouseActionParams {
    /// Mouse action to perform.
    pub kind: MouseActionKindParam,
    /// Logical X coordinate (mapped and bounds-checked via `DisplayGeometry::logical_to_stream`).
    pub x: Option<f64>,
    /// Logical Y coordinate (mapped and bounds-checked via `DisplayGeometry::logical_to_stream`).
    pub y: Option<f64>,
    /// Target logical X coordinate for `drag`.
    pub to_x: Option<f64>,
    /// Target logical Y coordinate for `drag`.
    pub to_y: Option<f64>,
    /// Pointer button (defaults to left for click/down/up/drag, right for right_click).
    pub button: Option<MouseButtonParam>,
    /// Horizontal scroll delta.
    #[serde(default)]
    pub scroll_x: i32,
    /// Vertical scroll delta.
    #[serde(default)]
    pub scroll_y: i32,
}

/// Parameters for `keyboard_type`.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct KeyboardTypeParams {
    /// Unicode text to type over the reliable control channel.
    pub text: String,
}

/// Parameters for `keyboard_hotkey`.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct KeyboardHotkeyParams {
    /// Ordered key chord names, e.g. `["Ctrl", "C"]` or `["Alt", "Tab"]`.
    pub keys: Vec<String>,
}

/// Parameters for `clipboard_set`.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct ClipboardSetParams {
    /// Plain-text value to write to the remote clipboard.
    pub text: String,
}

/// Supported `agent_control` actions exposed to MCP callers.
///
/// Human-only actions (`ApproveSession`, `DenySession`, `ResetKillSwitch`) are
/// intentionally NOT exposed as agent tools.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentControlActionParam {
    RequestControl,
    ReleaseControl,
    SelectSpectatorDisplay,
    PauseForHuman,
    Status,
    AuditTail,
}

impl From<AgentControlActionParam> for WireAgentControlAction {
    fn from(action: AgentControlActionParam) -> Self {
        match action {
            AgentControlActionParam::RequestControl => Self::RequestControl,
            AgentControlActionParam::ReleaseControl => Self::ReleaseControl,
            AgentControlActionParam::SelectSpectatorDisplay => Self::SelectSpectatorDisplay,
            AgentControlActionParam::PauseForHuman => Self::PauseForHuman,
            AgentControlActionParam::Status => Self::Status,
            AgentControlActionParam::AuditTail => Self::AuditTail,
        }
    }
}

/// Parameters for `agent_control`.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct AgentControlParams {
    /// Safety/lease control action to perform.
    pub action: AgentControlActionParam,
    /// Optional human-readable reason (shown in session approval UI and audit log).
    pub reason: Option<String>,
    /// Maximum number of entries to return for `audit_tail` (capped at 64).
    pub limit: Option<usize>,
}

/// Supported `dev_process` actions.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProcessActionParam {
    Status,
    Launch,
    Stop,
    Restart,
    ForceKill,
}

impl From<ProcessActionParam> for ProcessAction {
    fn from(action: ProcessActionParam) -> Self {
        match action {
            ProcessActionParam::Status => Self::Status,
            ProcessActionParam::Launch => Self::Launch,
            ProcessActionParam::Stop => Self::Stop,
            ProcessActionParam::Restart => Self::Restart,
            ProcessActionParam::ForceKill => Self::ForceKill,
        }
    }
}

/// Parameters for `dev_process`.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct DevProcessParams {
    /// Allowlisted target process name (`butterpollo` or `nightjar`).
    pub process: String,
    /// Lifecycle action to perform.
    pub action: ProcessActionParam,
}

/// Parameters for `dev_logs`.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
pub struct DevLogsParams {
    /// Optional minimum log level (`trace`, `debug`, `info`, `warn`, `error`).
    pub level: Option<String>,
    /// Optional target prefix filter.
    pub target_prefix: Option<String>,
    /// Maximum log entries to return (default 100, capped at 500).
    pub limit: Option<usize>,
}

/// Supported `dev_config` actions.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DevConfigActionParam {
    Get,
    Diff,
    Patch,
    SwitchProfile,
    VerifyMigration,
}

impl From<DevConfigActionParam> for WireDevConfigAction {
    fn from(action: DevConfigActionParam) -> Self {
        match action {
            DevConfigActionParam::Get => Self::Get,
            DevConfigActionParam::Diff => Self::Diff,
            DevConfigActionParam::Patch => Self::Patch,
            DevConfigActionParam::SwitchProfile => Self::SwitchProfile,
            DevConfigActionParam::VerifyMigration => Self::VerifyMigration,
        }
    }
}

/// Parameters for `dev_config`.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct DevConfigParams {
    /// Configuration operation.
    pub action: DevConfigActionParam,
    /// Configuration key (for `get`/`patch`).
    pub key: Option<String>,
    /// JSON value string (for `patch`).
    pub value_json: Option<String>,
    /// Target profile name (`gaming` or `workstation`) for `switch_profile`.
    pub profile: Option<String>,
}

/// Supported `dev_fault_inject` fault kinds.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DevFaultKindParam {
    IdrRequest,
    PacketLossPct,
    JitterMs,
    BandwidthCapKbps,
    DisconnectReconnect,
    ClearAll,
}

impl From<DevFaultKindParam> for WireDevFaultKind {
    fn from(kind: DevFaultKindParam) -> Self {
        match kind {
            DevFaultKindParam::IdrRequest => Self::IdrRequest,
            DevFaultKindParam::PacketLossPct => Self::PacketLossPct,
            DevFaultKindParam::JitterMs => Self::JitterMs,
            DevFaultKindParam::BandwidthCapKbps => Self::BandwidthCapKbps,
            DevFaultKindParam::DisconnectReconnect => Self::DisconnectReconnect,
            DevFaultKindParam::ClearAll => Self::ClearAll,
        }
    }
}

/// Parameters for `dev_fault_inject`.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
pub struct DevFaultInjectParams {
    /// Synthetic fault kind to inject or clear.
    pub kind: DevFaultKindParam,
    /// Optional numeric parameter (e.g. packet loss %, jitter ms, bitrate cap kbps).
    pub value: Option<f64>,
    /// Optional duration in milliseconds.
    pub duration_ms: Option<u64>,
}

#[tool_router(router = computer_use_router)]
impl RubylightMcpServer {
    /// Inspects active session mode, virtual display dimensions, DPI scale,
    /// agent control state, human-override cooldown, and held inputs.
    #[tool(
        name = "session_status",
        description = "Returns active streaming mode, virtual display dimensions and DPI scale, agent control state, human-override cooldown, and held keys/buttons."
    )]
    async fn session_status(&self) -> Result<CallToolResult, ErrorData> {
        match self
            .ipc
            .call(McpProfile::ComputerUse, McpOp::SessionStatus)
            .await
        {
            Ok(McpResult::SessionStatus(status)) => json_ok(&status),
            Ok(_) => tool_err("unexpected IPC response variant for session_status"),
            Err(err) => tool_err(err.to_string()),
        }
    }

    /// Captures the active screen frame, applies optional crop/downscale, and
    /// returns MCP `ImageContent` plus geometry metadata.
    #[tool(
        name = "screen_capture",
        description = "Captures the current screen frame with optional crop and max_width downscale, returning ImageContent and exact display geometry/DPI metadata."
    )]
    async fn screen_capture(
        &self,
        Parameters(params): Parameters<ScreenCaptureParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let format: WireCaptureFormat = params.format.unwrap_or_default().into();
        let (capture, decoded) = match self.capture_raw_frame().await {
            Ok(pair) => pair,
            Err(msg) => return tool_err(msg),
        };

        let crop = params.crop.map(CaptureCrop::from);
        let processed = match crop_and_resize(&decoded.image, crop, params.max_width) {
            Ok(img) => img,
            Err(msg) => return tool_err(msg),
        };
        let encoded = match encode_image(&processed, format) {
            Ok(enc) => enc,
            Err(msg) => return tool_err(msg),
        };

        let meta = serde_json::json!({
            "width": encoded.width,
            "height": encoded.height,
            "logical_width": capture.geometry.logical_width,
            "logical_height": capture.geometry.logical_height,
            "dpi_scale": capture.geometry.dpi_scale,
            "display_id": capture.geometry.display_id,
            "spectator_isolated": capture.geometry.spectator_isolated,
            "seq": capture.seq,
            "frame_hash": capture.frame_hash,
            "format": encoded.format,
        });
        let meta_text = serde_json::to_string(&meta)
            .map_err(|err| ErrorData::internal_error(err.to_string(), None))?;

        Ok(CallToolResult::success(vec![
            ContentBlock::image(encoded.base64_data, encoded.mime_type),
            ContentBlock::text(meta_text),
        ]))
    }

    /// Polls screen frames until pixel delta exceeds `min_diff_pct` inside
    /// optional `region`, or until `timeout_ms` expires.
    #[tool(
        name = "wait_for_visual_change",
        description = "Waits for a visual pixel change inside an optional region, eliminating blind sleeps. Returns diff stats and updated ImageContent when changed."
    )]
    async fn wait_for_visual_change(
        &self,
        Parameters(params): Parameters<WaitForVisualChangeParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let timeout_ms = params
            .timeout_ms
            .unwrap_or(DEFAULT_WAIT_TIMEOUT_MS)
            .min(MAX_WAIT_TIMEOUT_MS);
        let min_diff_pct = params.min_diff_pct.unwrap_or(DEFAULT_MIN_DIFF_PCT);
        if !min_diff_pct.is_finite() || !(0.0..=100.0).contains(&min_diff_pct) {
            return Err(ErrorData::invalid_params(
                "min_diff_pct must be a finite number in [0.0, 100.0]",
                None,
            ));
        }

        let region = params.region.map(CaptureCrop::from);
        let format: WireCaptureFormat = params.format.unwrap_or_default().into();
        let start = Instant::now();
        let deadline = start + Duration::from_millis(timeout_ms);

        let cached_baseline = match params.since_hash {
            Some(target_hash) => {
                let guard = self.last_frame.lock().await;
                guard
                    .as_ref()
                    .filter(|f| f.frame_hash == target_hash)
                    .cloned()
            }
            None => None,
        };

        let (initial_capture, initial_decoded) = match self.capture_raw_frame().await {
            Ok(pair) => pair,
            Err(msg) => return tool_err(msg),
        };

        // Determine baseline frame:
        // - If `since_hash` matched our cached frame, compare immediately against that baseline.
        // - If `since_hash` was provided and differs from the newly captured frame, report change immediately.
        // - Otherwise, use the newly captured frame as baseline and poll for change.
        let baseline = if let Some(cached) = cached_baseline {
            let diff = match pixel_diff_pct(&cached.image, &initial_decoded.image, region) {
                Ok(d) => d,
                Err(msg) => return tool_err(msg),
            };
            if diff >= min_diff_pct {
                return build_change_result(ChangeResponse {
                    changed: true,
                    diff_pct: diff,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    frame_hash: initial_capture.frame_hash,
                    decoded: &initial_decoded,
                    region,
                    max_width: params.max_width,
                    format,
                });
            }
            cached
        } else if let Some(since_hash) = params.since_hash
            && initial_capture.frame_hash != since_hash
        {
            return build_change_result(ChangeResponse {
                changed: true,
                diff_pct: 100.0,
                elapsed_ms: start.elapsed().as_millis() as u64,
                frame_hash: initial_capture.frame_hash,
                decoded: &initial_decoded,
                region,
                max_width: params.max_width,
                format,
            });
        } else {
            initial_decoded.clone()
        };

        let mut last_diff = 0.0;
        let mut last_hash = initial_capture.frame_hash;

        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            tokio::time::sleep(WAIT_POLL_INTERVAL.min(remaining)).await;

            let (capture, decoded) = match self.capture_raw_frame().await {
                Ok(pair) => pair,
                Err(msg) => return tool_err(msg),
            };
            let diff = match pixel_diff_pct(&baseline.image, &decoded.image, region) {
                Ok(d) => d,
                Err(msg) => return tool_err(msg),
            };
            last_diff = diff;
            last_hash = capture.frame_hash;
            if diff >= min_diff_pct {
                return build_change_result(ChangeResponse {
                    changed: true,
                    diff_pct: diff,
                    elapsed_ms: start.elapsed().as_millis() as u64,
                    frame_hash: capture.frame_hash,
                    decoded: &decoded,
                    region,
                    max_width: params.max_width,
                    format,
                });
            }
        }

        let summary = serde_json::json!({
            "changed": false,
            "diff_pct": last_diff,
            "elapsed_ms": start.elapsed().as_millis() as u64,
            "frame_hash": last_hash,
        });
        json_ok(&summary)
    }

    /// Sends a pointer action after validating and mapping logical coordinates
    /// via `DisplayGeometry::logical_to_stream`.
    #[tool(
        name = "mouse_action",
        description = "Performs move, click, double_click, right_click, down, up, drag, or scroll using logical coordinates validated via DisplayGeometry::logical_to_stream."
    )]
    async fn mouse_action(
        &self,
        Parameters(params): Parameters<MouseActionParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let status = match self
            .ipc
            .call(McpProfile::ComputerUse, McpOp::SessionStatus)
            .await
        {
            Ok(McpResult::SessionStatus(status)) => status,
            Ok(_) => return tool_err("unexpected IPC response variant for session_status"),
            Err(err) => return tool_err(err.to_string()),
        };

        let mapped_start = match (params.x, params.y) {
            (Some(x), Some(y)) => match status.geometry.logical_to_stream(x, y) {
                Ok(px) => Some(px),
                Err(msg) => return tool_err(format!("invalid mouse coordinates: {msg}")),
            },
            (None, None) => {
                if matches!(params.kind, MouseActionKindParam::Scroll) {
                    None
                } else {
                    return Err(ErrorData::invalid_params(
                        "x and y are required for non-scroll mouse actions",
                        None,
                    ));
                }
            }
            _ => {
                return Err(ErrorData::invalid_params(
                    "x and y must both be provided or both omitted",
                    None,
                ));
            }
        };

        let mapped_end = match (params.to_x, params.to_y) {
            (Some(tx), Some(ty)) => match status.geometry.logical_to_stream(tx, ty) {
                Ok(px) => Some(px),
                Err(msg) => return tool_err(format!("invalid drag target coordinates: {msg}")),
            },
            (None, None) => {
                if matches!(params.kind, MouseActionKindParam::Drag) {
                    return Err(ErrorData::invalid_params(
                        "to_x and to_y are required for drag actions",
                        None,
                    ));
                }
                None
            }
            _ => {
                return Err(ErrorData::invalid_params(
                    "to_x and to_y must both be provided or both omitted",
                    None,
                ));
            }
        };

        let req = MouseActionReq {
            kind: params.kind.into(),
            x: params.x,
            y: params.y,
            to_x: params.to_x,
            to_y: params.to_y,
            button: params.button.map(WireMouseButton::from),
            scroll_x: params.scroll_x,
            scroll_y: params.scroll_y,
        };

        match self
            .ipc
            .call(McpProfile::ComputerUse, McpOp::MouseAction(req))
            .await
        {
            Ok(McpResult::Ack { detail }) => {
                let payload = serde_json::json!({
                    "ok": true,
                    "kind": params.kind,
                    "stream": mapped_start.map(|(x, y)| serde_json::json!({ "x": x, "y": y })),
                    "stream_to": mapped_end.map(|(x, y)| serde_json::json!({ "x": x, "y": y })),
                    "dpi_scale": status.geometry.dpi_scale,
                    "detail": detail,
                });
                json_ok(&payload)
            }
            Ok(_) => tool_err("unexpected IPC response variant for mouse_action"),
            Err(err) => tool_err(err.to_string()),
        }
    }

    /// Sends Unicode text input over the reliable control channel.
    #[tool(
        name = "keyboard_type",
        description = "Types Unicode text over the reliable control channel (requires active approved agent control lease)."
    )]
    async fn keyboard_type(
        &self,
        Parameters(params): Parameters<KeyboardTypeParams>,
    ) -> Result<CallToolResult, ErrorData> {
        if params.text.is_empty() {
            return Err(ErrorData::invalid_params("text must be non-empty", None));
        }
        match self
            .ipc
            .call(
                McpProfile::ComputerUse,
                McpOp::KeyboardType { text: params.text },
            )
            .await
        {
            Ok(McpResult::Ack { detail }) => json_ok(&serde_json::json!({
                "ok": true,
                "detail": detail,
            })),
            Ok(_) => tool_err("unexpected IPC response variant for keyboard_type"),
            Err(err) => tool_err(err.to_string()),
        }
    }

    /// Sends a keyboard chord with guaranteed modifier-release tracking on the bridge.
    #[tool(
        name = "keyboard_hotkey",
        description = "Presses and releases a keyboard chord (e.g. [\"Ctrl\", \"C\"]) with guaranteed modifier-release tracking."
    )]
    async fn keyboard_hotkey(
        &self,
        Parameters(params): Parameters<KeyboardHotkeyParams>,
    ) -> Result<CallToolResult, ErrorData> {
        if params.keys.is_empty() || params.keys.iter().any(|k| k.trim().is_empty()) {
            return Err(ErrorData::invalid_params(
                "keys must contain at least one non-empty key name",
                None,
            ));
        }
        match self
            .ipc
            .call(
                McpProfile::ComputerUse,
                McpOp::KeyboardHotkey { keys: params.keys },
            )
            .await
        {
            Ok(McpResult::Ack { detail }) => json_ok(&serde_json::json!({
                "ok": true,
                "detail": detail,
            })),
            Ok(_) => tool_err("unexpected IPC response variant for keyboard_hotkey"),
            Err(err) => tool_err(err.to_string()),
        }
    }

    /// Reads plain text from the remote clipboard (contents are redacted in audit logs).
    #[tool(
        name = "clipboard_get",
        description = "Reads the current clipboard text (redacted in safety audit logs)."
    )]
    async fn clipboard_get(&self) -> Result<CallToolResult, ErrorData> {
        match self
            .ipc
            .call(McpProfile::ComputerUse, McpOp::ClipboardGet)
            .await
        {
            Ok(McpResult::Clipboard { text }) => json_ok(&serde_json::json!({ "text": text })),
            Ok(_) => tool_err("unexpected IPC response variant for clipboard_get"),
            Err(err) => tool_err(err.to_string()),
        }
    }

    /// Writes plain text to the remote clipboard (contents are redacted in audit logs).
    #[tool(
        name = "clipboard_set",
        description = "Writes plain text to the remote clipboard (value is redacted in safety audit logs)."
    )]
    async fn clipboard_set(
        &self,
        Parameters(params): Parameters<ClipboardSetParams>,
    ) -> Result<CallToolResult, ErrorData> {
        match self
            .ipc
            .call(
                McpProfile::ComputerUse,
                McpOp::ClipboardSet { text: params.text },
            )
            .await
        {
            Ok(McpResult::Ack { detail }) => json_ok(&serde_json::json!({
                "ok": true,
                "detail": detail,
            })),
            Ok(_) => tool_err("unexpected IPC response variant for clipboard_set"),
            Err(err) => tool_err(err.to_string()),
        }
    }

    /// Manages agent control leases, spectator display selection, human pause,
    /// status, and redacted audit tailing.
    #[tool(
        name = "agent_control",
        description = "Manages agent control lease: request_control, release_control, select_spectator_display, pause_for_human, status, or audit_tail."
    )]
    async fn agent_control(
        &self,
        Parameters(params): Parameters<AgentControlParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let limit = params.limit.map(|n| n.min(MAX_AUDIT_TAIL_LIMIT));
        match self
            .ipc
            .call(
                McpProfile::ComputerUse,
                McpOp::AgentControl {
                    action: params.action.into(),
                    reason: params.reason,
                    limit,
                },
            )
            .await
        {
            Ok(McpResult::AgentControl {
                state,
                hud,
                audit,
                spectator_display_id,
                detail,
            }) => json_ok(&serde_json::json!({
                "state": state,
                "hud": hud,
                "audit": audit,
                "spectator_display_id": spectator_display_id,
                "detail": detail,
            })),
            Ok(_) => tool_err("unexpected IPC response variant for agent_control"),
            Err(err) => tool_err(err.to_string()),
        }
    }
}

#[tool_router(router = dev_router)]
impl RubylightMcpServer {
    /// Manages allowlisted `butterpollo` / `nightjar` processes only (no shell).
    #[tool(
        name = "dev_process",
        description = "DEV ONLY: status, launch, stop, restart, or force_kill allowlisted butterpollo or nightjar processes (no arbitrary shell execution)."
    )]
    async fn dev_process(
        &self,
        Parameters(params): Parameters<DevProcessParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let target = match ManagedProcess::parse_allowlisted(&params.process) {
            Ok(p) => p,
            Err(msg) => return tool_err(msg),
        };
        match execute_process_action(target, params.action.into()).await {
            Ok(res) => json_ok(&res),
            Err(msg) => tool_err(msg),
        }
    }

    /// Reads a lock-free pipeline telemetry snapshot (`TelemetrySnapshot`).
    #[tool(
        name = "dev_telemetry",
        description = "DEV ONLY: returns a lock-free streaming pipeline TelemetrySnapshot."
    )]
    async fn dev_telemetry(&self) -> Result<CallToolResult, ErrorData> {
        match self.ipc.call(McpProfile::Dev, McpOp::DevTelemetry).await {
            Ok(McpResult::DevTelemetry(snapshot)) => json_ok(&snapshot),
            Ok(_) => tool_err("unexpected IPC response variant for dev_telemetry"),
            Err(err) => tool_err(err.to_string()),
        }
    }

    /// Tails filtered tracing logs from the target bridge ring buffer.
    #[tool(
        name = "dev_logs",
        description = "DEV ONLY: tails filtered tracing logs by level, target_prefix, and limit."
    )]
    async fn dev_logs(
        &self,
        Parameters(params): Parameters<DevLogsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        let limit = Some(params.limit.unwrap_or(100).min(MAX_DEV_LOGS_LIMIT));
        match self
            .ipc
            .call(
                McpProfile::Dev,
                McpOp::DevLogs {
                    level: params.level,
                    target: params.target_prefix,
                    limit,
                },
            )
            .await
        {
            Ok(McpResult::DevLogs { entries }) => {
                json_ok(&serde_json::json!({ "entries": entries }))
            }
            Ok(_) => tool_err("unexpected IPC response variant for dev_logs"),
            Err(err) => tool_err(err.to_string()),
        }
    }

    /// Reads, diffs, patches, switches profile, or verifies config migration.
    #[tool(
        name = "dev_config",
        description = "DEV ONLY: get, diff, patch, switch_profile (gaming|workstation), or verify_migration on bridge configuration."
    )]
    async fn dev_config(
        &self,
        Parameters(params): Parameters<DevConfigParams>,
    ) -> Result<CallToolResult, ErrorData> {
        if matches!(params.action, DevConfigActionParam::SwitchProfile)
            && !matches!(
                params.profile.as_deref(),
                Some("gaming") | Some("workstation")
            )
        {
            return Err(ErrorData::invalid_params(
                "switch_profile requires profile to be 'gaming' or 'workstation'",
                None,
            ));
        }

        match self
            .ipc
            .call(
                McpProfile::Dev,
                McpOp::DevConfig {
                    action: params.action.into(),
                    key: params.key,
                    value_json: params.value_json,
                    profile: params.profile,
                },
            )
            .await
        {
            Ok(McpResult::DevConfig {
                json,
                applied,
                detail,
            }) => json_ok(&serde_json::json!({
                "json": json,
                "applied": applied,
                "detail": detail,
            })),
            Ok(_) => tool_err("unexpected IPC response variant for dev_config"),
            Err(err) => tool_err(err.to_string()),
        }
    }

    /// Injects or clears synthetic streaming faults for resilience testing.
    #[tool(
        name = "dev_fault_inject",
        description = "DEV ONLY: injects synthetic faults (idr_request, packet_loss_pct, jitter_ms, bandwidth_cap_kbps, disconnect_reconnect, clear_all)."
    )]
    async fn dev_fault_inject(
        &self,
        Parameters(params): Parameters<DevFaultInjectParams>,
    ) -> Result<CallToolResult, ErrorData> {
        if let Some(val) = params.value
            && !val.is_finite()
        {
            return Err(ErrorData::invalid_params("value must be finite", None));
        }
        match self
            .ipc
            .call(
                McpProfile::Dev,
                McpOp::DevFaultInject {
                    kind: params.kind.into(),
                    value: params.value,
                    duration_ms: params.duration_ms,
                },
            )
            .await
        {
            Ok(McpResult::DevFaultInject { applied, detail }) => json_ok(&serde_json::json!({
                "applied": applied,
                "detail": detail,
            })),
            Ok(_) => tool_err("unexpected IPC response variant for dev_fault_inject"),
            Err(err) => tool_err(err.to_string()),
        }
    }

    /// Reports virtual-display, audio-route, and stuck-key watchdog health.
    #[tool(
        name = "dev_watchdogs",
        description = "DEV ONLY: returns virtual-display, audio-route, and stuck-key watchdog health report."
    )]
    async fn dev_watchdogs(&self) -> Result<CallToolResult, ErrorData> {
        match self.ipc.call(McpProfile::Dev, McpOp::DevWatchdogs).await {
            Ok(McpResult::DevWatchdogs(report)) => json_ok(&report),
            Ok(_) => tool_err("unexpected IPC response variant for dev_watchdogs"),
            Err(err) => tool_err(err.to_string()),
        }
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for RubylightMcpServer {
    fn get_info(&self) -> ServerConfig {
        let instructions = if self.dev_enabled {
            "Rubylight dual-mode MCP server (computer-use + dev diagnostics enabled). Control actions require explicit opt-in and human approval; human input always preempts."
        } else {
            "Rubylight computer-use MCP server. Control actions require explicit opt-in and human approval; human input always preempts."
        };
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions(instructions)
    }
}

struct ChangeResponse<'a> {
    changed: bool,
    diff_pct: f64,
    elapsed_ms: u64,
    frame_hash: u64,
    decoded: &'a DecodedFrame,
    region: Option<CaptureCrop>,
    max_width: Option<u32>,
    format: WireCaptureFormat,
}

fn build_change_result(resp: ChangeResponse<'_>) -> Result<CallToolResult, ErrorData> {
    let processed = match crop_and_resize(&resp.decoded.image, resp.region, resp.max_width) {
        Ok(img) => img,
        Err(msg) => return tool_err(msg),
    };
    let encoded = match encode_image(&processed, resp.format) {
        Ok(enc) => enc,
        Err(msg) => return tool_err(msg),
    };
    let summary = serde_json::json!({
        "changed": resp.changed,
        "diff_pct": resp.diff_pct,
        "elapsed_ms": resp.elapsed_ms,
        "frame_hash": resp.frame_hash,
        "width": encoded.width,
        "height": encoded.height,
        "format": encoded.format,
    });
    let text = serde_json::to_string(&summary)
        .map_err(|err| ErrorData::internal_error(err.to_string(), None))?;
    Ok(CallToolResult::success(vec![
        ContentBlock::image(encoded.base64_data, encoded.mime_type),
        ContentBlock::text(text),
    ]))
}

fn json_ok<T: Serialize>(value: &T) -> Result<CallToolResult, ErrorData> {
    let text = serde_json::to_string(value)
        .map_err(|err| ErrorData::internal_error(err.to_string(), None))?;
    Ok(CallToolResult::success(vec![ContentBlock::text(text)]))
}

fn tool_err(message: impl Into<String>) -> Result<CallToolResult, ErrorData> {
    Ok(CallToolResult::error(vec![ContentBlock::text(
        message.into(),
    )]))
}
