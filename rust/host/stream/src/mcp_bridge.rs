//! Host stream runtime wiring for the portable MCP bridge core.
//!
//! Connects [`butterpollo_session::mcp_bridge::HostMcpDispatcher`] to the live
//! [`Host`] session registry, lock-free [`butterpollo_session::session::Stats::mcp_snapshot`],
//! opt-in [`crate::logging`] developer log ring, and [`WorkstationRuntime::interrupt`]
//! panic kill-switch hook.
//!
//! This module lives outside `stream/**` and never reads raw `Config` fields on
//! the media hot path. The bridge stays disabled by default until explicitly
//! opted in via CLI flags or host configuration.

use std::sync::{Arc, atomic::Ordering};

use butterpollo_session::mcp_bridge::{HostMcpBackend, HostMcpDispatcher};
use rubylight_native_api::mcp_ipc::{
    AgentGuardConfig, AgentHudSnapshot, DevConfigAction, DevFaultKind, DevLogEntry,
    DisplayGeometry, HeldRelease, McpErrorCode, McpIpcError, MouseActionReq, TelemetrySnapshot,
    WatchdogReport,
};

use crate::logging;
use crate::state::Host;

/// Host stream backend implementing [`HostMcpBackend`] against [`Host`].
pub struct StreamMcpBackend {
    host: Arc<Host>,
}

impl StreamMcpBackend {
    /// Creates a new backend bound to `host`.
    pub fn new(host: Arc<Host>) -> Self {
        Self { host }
    }

    fn active_session(&self) -> Option<Arc<crate::state::Session>> {
        let sessions = self
            .host
            .sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        sessions.active.values().next().cloned()
    }
}

impl HostMcpBackend for StreamMcpBackend {
    fn session_status(&self) -> (bool, String, Option<String>, DisplayGeometry) {
        let active = self.active_session();
        let mode = if self.host.work_runtime.get().is_some() {
            "work".to_owned()
        } else {
            "desktop".to_owned()
        };
        let Some(session) = active else {
            return (
                false,
                mode,
                None,
                DisplayGeometry {
                    stream_width: 0,
                    stream_height: 0,
                    logical_width: 0,
                    logical_height: 0,
                    dpi_scale: 1.0,
                    display_id: None,
                    spectator_isolated: false,
                },
            );
        };
        let (w, h) = (session.config.width, session.config.height);
        let active_app = (session.launch.app_id != 0).then(|| session.launch.app_id.to_string());
        (
            !session.stopping(),
            mode,
            active_app,
            DisplayGeometry {
                stream_width: w,
                stream_height: h,
                logical_width: w,
                logical_height: h,
                dpi_scale: 1.0,
                display_id: None,
                spectator_isolated: false,
            },
        )
    }

    fn capture_frame_rgba(&self) -> Result<(u32, u32, Vec<u8>, u64), McpIpcError> {
        Err(McpIpcError::new(
            McpErrorCode::Unsupported,
            "host screen capture adapter is not attached",
        ))
    }

    fn inject_mouse(
        &self,
        _req: &MouseActionReq,
        _geom: &DisplayGeometry,
    ) -> Result<(), McpIpcError> {
        Err(McpIpcError::new(
            McpErrorCode::Unsupported,
            "host input injection adapter is not attached",
        ))
    }

    fn inject_text(&self, _text: &str) -> Result<(), McpIpcError> {
        Err(McpIpcError::new(
            McpErrorCode::Unsupported,
            "host input injection adapter is not attached",
        ))
    }

    fn inject_hotkey(&self, _keys: &[String]) -> Result<(), McpIpcError> {
        Err(McpIpcError::new(
            McpErrorCode::Unsupported,
            "host input injection adapter is not attached",
        ))
    }

    fn release_held(&self, release: &HeldRelease) {
        if !release.is_empty() {
            tracing::info!(
                keys = release.keys.len(),
                buttons = release.buttons.len(),
                "MCP guard requested release of held inputs"
            );
        }
    }

    fn clipboard_get(&self) -> Result<Option<String>, McpIpcError> {
        Err(McpIpcError::new(
            McpErrorCode::Unsupported,
            "host clipboard adapter is not attached",
        ))
    }

    fn clipboard_set(&self, _text: &str) -> Result<(), McpIpcError> {
        Err(McpIpcError::new(
            McpErrorCode::Unsupported,
            "host clipboard adapter is not attached",
        ))
    }

    fn on_panic_kill_switch(&self) {
        if let Some(workstation) = self.host.work_runtime.get() {
            workstation.interrupt();
        }
    }

    fn telemetry(&self) -> TelemetrySnapshot {
        let Some(session) = self.active_session() else {
            return TelemetrySnapshot {
                frames: 0,
                packets: 0,
                bytes: 0,
                idr_requests: 0,
                frames_lost_on_send: 0,
                frames_replaced: 0,
                fps: 0.0,
                capture_ms: 0.0,
                encode_ms: 0.0,
                network_ms: 0.0,
                decode_ms: 0.0,
                present_ms: 0.0,
                pacing_variance_ms: 0.0,
                jitter_buffer_ms: 0.0,
                packet_loss_pct: 0.0,
                bitrate_kbps: 0,
                codec: "none".to_owned(),
                chroma_444: false,
                hdr: false,
                mcp_idle_overhead_us: 0,
            };
        };
        let codec = codec_name(session.config.codec);
        let bitrate_kbps = session.bitrate.load(Ordering::Relaxed);
        let chroma_444 = session.config.chroma() != "420";
        let hdr = session.hdr_active();
        session
            .stats
            .mcp_snapshot(codec, bitrate_kbps, chroma_444, hdr)
    }

    fn logs(
        &self,
        level: Option<&str>,
        target_prefix: Option<&str>,
        limit: usize,
    ) -> Vec<DevLogEntry> {
        logging::tail_dev_logs(level, target_prefix, limit)
    }

    fn dev_config(
        &self,
        action: DevConfigAction,
        _patch: Option<&serde_json::Value>,
        _profile: Option<&str>,
    ) -> Result<serde_json::Value, McpIpcError> {
        match action {
            DevConfigAction::Get => Ok(serde_json::json!({
                "config_version": self.host.config_version.load(Ordering::Relaxed),
                "workstation_registered": self.host.work_runtime.get().is_some(),
                "dev_log_ring_enabled": logging::dev_log_ring_enabled(),
            })),
            DevConfigAction::Diff
            | DevConfigAction::Patch
            | DevConfigAction::SwitchProfile
            | DevConfigAction::VerifyMigration => Err(McpIpcError::new(
                McpErrorCode::Unsupported,
                "live dev config mutation is not enabled on this host build",
            )),
        }
    }

    fn dev_fault_inject(
        &self,
        _kind: DevFaultKind,
        _value: Option<f64>,
    ) -> Result<String, McpIpcError> {
        Err(McpIpcError::new(
            McpErrorCode::Unsupported,
            "synthetic fault injection is not enabled on this host build",
        ))
    }

    fn dev_watchdogs(&self) -> WatchdogReport {
        WatchdogReport {
            virtual_display_active: false,
            virtual_display_orphaned: false,
            audio_route_active: false,
            audio_restored_cleanly: true,
            held_keys_count: 0,
            held_buttons_count: 0,
            agent_watchdog_ok: true,
        }
    }
}

/// High-level host stream wrapper around [`HostMcpDispatcher`].
pub struct StreamMcpBridge {
    backend: Arc<StreamMcpBackend>,
    dispatcher: Arc<HostMcpDispatcher>,
}

impl StreamMcpBridge {
    /// Creates a bridge with explicit guard configuration and dev-profile opt-in.
    /// When `allow_dev` is `true`, enables the opt-in tracing ring buffer in
    /// [`crate::logging`].
    pub fn new(host: Arc<Host>, config: AgentGuardConfig, allow_dev: bool) -> Self {
        if allow_dev {
            logging::set_dev_log_ring_enabled(true);
        }
        let backend = Arc::new(StreamMcpBackend::new(host));
        let dispatcher = Arc::new(HostMcpDispatcher::new(
            config,
            Arc::clone(&backend) as Arc<dyn HostMcpBackend>,
            allow_dev,
        ));
        Self {
            backend,
            dispatcher,
        }
    }

    /// Creates a fail-closed bridge (agent control disabled, dev profile disabled,
    /// tracing ring untouched).
    pub fn disabled(host: Arc<Host>) -> Self {
        let backend = Arc::new(StreamMcpBackend::new(host));
        let dispatcher = Arc::new(HostMcpDispatcher::disabled(
            Arc::clone(&backend) as Arc<dyn HostMcpBackend>
        ));
        Self {
            backend,
            dispatcher,
        }
    }

    /// Returns the underlying portable [`HostMcpDispatcher`].
    pub fn dispatcher(&self) -> &Arc<HostMcpDispatcher> {
        &self.dispatcher
    }

    /// Returns a lightweight safety HUD snapshot for the Host Web Console.
    pub fn hud_snapshot(&self, now_ms: u64) -> AgentHudSnapshot {
        self.dispatcher.hud_snapshot(now_ms)
    }

    /// Records human input and immediately releases any preempted agent inputs.
    pub fn note_human_input(&self, now_ms: u64) -> Option<HeldRelease> {
        self.dispatcher.note_human_input(now_ms)
    }

    /// Triggers the panic kill switch, releasing held inputs and interrupting
    /// [`crate::workstation::WorkstationRuntime`] when present.
    pub fn trigger_panic_kill_switch(&self, now_ms: u64) -> HeldRelease {
        self.dispatcher.trigger_panic_kill_switch(now_ms)
    }

    /// Reads live lock-free telemetry from the active session (or zeroes when idle).
    pub fn telemetry(&self) -> TelemetrySnapshot {
        self.backend.telemetry()
    }

    /// Reads recent log entries from the opt-in developer log ring.
    pub fn logs(
        &self,
        level: Option<&str>,
        target_prefix: Option<&str>,
        limit: usize,
    ) -> Vec<DevLogEntry> {
        logging::tail_dev_logs(level, target_prefix, limit)
    }
}

fn codec_name(codec: u8) -> &'static str {
    match codec {
        0 => "h264",
        1 => "hevc",
        2 => "av1",
        3 => "pyrowave",
        _ => "unknown",
    }
}

/// Windows named-pipe adapter stub matching the workstation pipe conventions in
/// `butterpollo_win_io::ipc::workstation`.
///
/// The full Win32 ACL / token-pinned server loop is intentionally deferred to
/// Tier 1 Windows compilation and verification.
#[cfg(windows)]
pub mod windows_pipe {
    use super::*;

    /// Dedicated named-pipe prefix for the Windows host MCP bridge.
    pub const MCP_PIPE_PREFIX: &str = r"\\.\pipe\Rubylight.Mcp.";

    /// Builds a validated local pipe name under [`MCP_PIPE_PREFIX`].
    pub fn pipe_name(suffix: &str) -> Result<String, McpIpcError> {
        if suffix.is_empty()
            || !suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(McpIpcError::new(
                McpErrorCode::Invalid,
                "invalid MCP named-pipe suffix",
            ));
        }
        Ok(format!("{MCP_PIPE_PREFIX}{suffix}"))
    }

    /// Placeholder adapter holding the resolved pipe name and dispatcher for
    /// Tier 1 Windows named-pipe transport wiring.
    pub struct WindowsNamedPipeMcpAdapter {
        pipe_path: String,
        dispatcher: Arc<HostMcpDispatcher>,
    }

    impl WindowsNamedPipeMcpAdapter {
        /// Creates a new adapter stub without binding or listening yet.
        pub fn new(suffix: &str, dispatcher: Arc<HostMcpDispatcher>) -> Result<Self, McpIpcError> {
            Ok(Self {
                pipe_path: pipe_name(suffix)?,
                dispatcher,
            })
        }

        /// Returns the configured Windows named-pipe path.
        pub fn pipe_path(&self) -> &str {
            &self.pipe_path
        }

        /// Returns the underlying dispatcher.
        pub fn dispatcher(&self) -> &Arc<HostMcpDispatcher> {
            &self.dispatcher
        }
    }
}
