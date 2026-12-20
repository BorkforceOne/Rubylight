//! Host stream runtime wiring for the portable MCP bridge core.
//!
//! Connects [`butterpollo_session::mcp_bridge::HostMcpDispatcher`] to the live
//! [`Host`] session registry, lock-free [`butterpollo_session::session::Stats::mcp_snapshot`],
//! opt-in [`crate::logging`] developer log ring, [`WorkstationRuntime::interrupt`]
//! panic kill-switch hook, Windows clipboard, held-input release, isolated
//! spectator virtual display leases, and the local Windows named-pipe / Unix
//! socket IPC server.
//!
//! This module lives outside `stream/**` and never reads raw `Config` fields on
//! the media hot path. The bridge stays disabled by default until explicitly
//! opted in via CLI flags or host configuration.

use std::sync::{
    Arc, Mutex, OnceLock, RwLock, Weak,
    atomic::{AtomicBool, Ordering},
};

use butterpollo_session::mcp_bridge::{
    HostMcpBackend, HostMcpDispatcher, SpectatorDisplayLeaseInfo, unix_time_ms,
};
use rubylight_native_api::mcp_ipc::{
    AgentGuardConfig, AgentHudSnapshot, AgentState, BridgeInfo, DevConfigAction, DevFaultKind,
    DevLogEntry, DisplayGeometry, HeldRelease, McpErrorCode, McpIpcError, McpTarget,
    MouseActionReq, TelemetrySnapshot, WatchdogReport, default_host_endpoint,
};

use crate::logging;
use crate::state::Host;

type ActiveBridgeEntry = (Weak<Host>, Arc<StreamMcpBridge>);

fn bridge_registry() -> &'static RwLock<Vec<ActiveBridgeEntry>> {
    static REGISTRY: OnceLock<RwLock<Vec<ActiveBridgeEntry>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(Vec::new()))
}

/// Registers the active [`StreamMcpBridge`] for `host` so web and lifecycle
/// modules can read HUD snapshots and invoke safety controls without holding
/// extra fields on [`Host`].
pub fn install_bridge(host: &Arc<Host>, bridge: Arc<StreamMcpBridge>) {
    let mut reg = bridge_registry()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    reg.retain(|(weak, _)| weak.strong_count() > 0 && !weak.ptr_eq(&Arc::downgrade(host)));
    reg.push((Arc::downgrade(host), bridge));
}

/// Returns the active [`StreamMcpBridge`] registered for `host`, if any.
pub fn active_bridge(host: &Arc<Host>) -> Option<Arc<StreamMcpBridge>> {
    let target = Arc::downgrade(host);
    let reg = bridge_registry()
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    reg.iter()
        .find(|(weak, _)| weak.ptr_eq(&target))
        .map(|(_, bridge)| Arc::clone(bridge))
}

/// Unregisters and returns the active [`StreamMcpBridge`] for `host`, if any.
pub fn remove_bridge(host: &Arc<Host>) -> Option<Arc<StreamMcpBridge>> {
    let target = Arc::downgrade(host);
    let mut reg = bridge_registry()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    reg.retain(|(weak, _)| weak.strong_count() > 0);
    let pos = reg.iter().position(|(weak, _)| weak.ptr_eq(&target))?;
    Some(reg.swap_remove(pos).1)
}

/// Win32 `RegisterHotKey` modifier flags (portable numeric values so parsing is
/// tested identically on Linux and Windows).
pub const HOTKEY_MOD_ALT: u32 = 0x0001;
pub const HOTKEY_MOD_CONTROL: u32 = 0x0002;
pub const HOTKEY_MOD_SHIFT: u32 = 0x0004;
pub const HOTKEY_MOD_WIN: u32 = 0x0008;
pub const HOTKEY_MOD_NOREPEAT: u32 = 0x4000;

/// Parsed Win32 global hotkey modifiers and virtual-key code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParsedHotkey {
    pub modifiers: u32,
    pub vk: u32,
}

fn vk_from_key_name(name: &str) -> Option<u16> {
    let lower = name.trim().to_ascii_lowercase();
    if lower.len() == 1 {
        let b = lower.as_bytes()[0];
        if b.is_ascii_alphabetic() {
            return Some(u16::from(b.to_ascii_uppercase()));
        }
        if b.is_ascii_digit() {
            return Some(u16::from(b));
        }
    }
    match lower.as_str() {
        "ctrl" | "control" => Some(0x11),
        "lctrl" | "lcontrol" => Some(0xA2),
        "rctrl" | "rcontrol" => Some(0xA3),
        "shift" => Some(0x10),
        "lshift" => Some(0xA0),
        "rshift" => Some(0xA1),
        "alt" | "menu" => Some(0x12),
        "lalt" | "lmenu" => Some(0xA4),
        "ralt" | "rmenu" => Some(0xA5),
        "win" | "super" | "meta" | "lwin" => Some(0x5B),
        "rwin" => Some(0x5C),
        "esc" | "escape" => Some(0x1B),
        "enter" | "return" => Some(0x0D),
        "tab" => Some(0x09),
        "space" => Some(0x20),
        "backspace" | "bksp" => Some(0x08),
        "delete" | "del" => Some(0x2E),
        "insert" | "ins" => Some(0x2D),
        "home" => Some(0x24),
        "end" => Some(0x23),
        "pageup" | "pgup" => Some(0x21),
        "pagedown" | "pgdn" => Some(0x22),
        "left" => Some(0x25),
        "up" => Some(0x26),
        "right" => Some(0x27),
        "down" => Some(0x28),
        "capslock" | "caps" => Some(0x14),
        "pause" => Some(0x13),
        "printscreen" | "prtsc" => Some(0x2C),
        s if s.starts_with('f') => s[1..]
            .parse::<u16>()
            .ok()
            .filter(|n| (1..=24).contains(n))
            .map(|n| 0x6F + n),
        _ => None,
    }
}

/// Parses a configured global panic shortcut (e.g. `Ctrl+Alt+Esc`) into Win32
/// `RegisterHotKey` modifiers + virtual key. Requires at least one modifier, no
/// duplicate modifiers, and exactly one non-modifier trigger key.
pub fn parse_panic_hotkey(spec: &str) -> Option<ParsedHotkey> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut modifiers = 0u32;
    let mut vk: Option<u32> = None;
    for raw in trimmed.split('+') {
        let token = raw.trim();
        if token.is_empty() {
            return None;
        }
        let lower = token.to_ascii_lowercase();
        let mod_bit = match lower.as_str() {
            "ctrl" | "control" => Some(HOTKEY_MOD_CONTROL),
            "alt" | "menu" => Some(HOTKEY_MOD_ALT),
            "shift" => Some(HOTKEY_MOD_SHIFT),
            "win" | "super" | "meta" => Some(HOTKEY_MOD_WIN),
            _ => None,
        };
        if let Some(bit) = mod_bit {
            if modifiers & bit != 0 {
                return None;
            }
            modifiers |= bit;
            continue;
        }
        if matches!(
            lower.as_str(),
            "lctrl"
                | "lcontrol"
                | "rctrl"
                | "rcontrol"
                | "lshift"
                | "rshift"
                | "lalt"
                | "lmenu"
                | "ralt"
                | "rmenu"
                | "lwin"
                | "rwin"
        ) {
            return None;
        }
        if vk.is_some() {
            return None;
        }
        vk = Some(u32::from(vk_from_key_name(&lower)?));
    }
    if modifiers == 0 {
        return None;
    }
    Some(ParsedHotkey {
        modifiers: modifiers | HOTKEY_MOD_NOREPEAT,
        vk: vk?,
    })
}

type SpectatorRecoverySlot = Arc<
    Mutex<
        Option<(
            Weak<butterpollo_win_display::display_arrangement::Lease>,
            Weak<butterpollo_win_display::display::Retained>,
        )>,
    >,
>;

enum SpectatorArrangementLease {
    Live(Arc<butterpollo_win_display::display_arrangement::Lease>),
    #[cfg(test)]
    Test(butterpollo_media_policy::display_policy::Arrangement),
}

impl SpectatorArrangementLease {
    fn is_isolated(&self) -> bool {
        match self {
            Self::Live(lease) => {
                lease.arrangement()
                    == butterpollo_media_policy::display_policy::Arrangement::Isolated
            }
            #[cfg(test)]
            Self::Test(arrangement) => {
                *arrangement == butterpollo_media_policy::display_policy::Arrangement::Isolated
            }
        }
    }
}

struct SpectatorDisplayLease {
    display_id: String,
    retained: Arc<butterpollo_win_display::display::Retained>,
    arrangement: Option<SpectatorArrangementLease>,
    isolated_verified: Arc<AtomicBool>,
    recovery_slot: SpectatorRecoverySlot,
}

impl SpectatorDisplayLease {
    fn is_verified(&self) -> bool {
        self.isolated_verified.load(Ordering::Acquire)
            && self
                .arrangement
                .as_ref()
                .is_some_and(SpectatorArrangementLease::is_isolated)
    }

    fn info(&self) -> SpectatorDisplayLeaseInfo {
        let (w, h, _, _) = self.retained.mode;
        SpectatorDisplayLeaseInfo {
            display_id: self.display_id.clone(),
            width: w,
            height: h,
            dpi_scale_pct: 100,
            isolated: self.is_verified(),
        }
    }
}

fn verify_isolated_placement(
    arrangement: butterpollo_media_policy::display_policy::Arrangement,
    topology_verified: bool,
) -> bool {
    arrangement == butterpollo_media_policy::display_policy::Arrangement::Isolated
        && topology_verified
}

fn run_spectator_recovery_step(
    isolated_verified: &AtomicBool,
    reapply_and_verify: impl FnOnce() -> anyhow::Result<bool>,
) -> anyhow::Result<()> {
    // Invalidate immediately before reapplying or querying topology so any
    // concurrent status check sees spectator_isolated = false until re-verified.
    isolated_verified.store(false, Ordering::Release);
    let verified = reapply_and_verify()?;
    if verified {
        isolated_verified.store(true, Ordering::Release);
        Ok(())
    } else {
        anyhow::bail!("spectator virtual display recovery failed isolated arrangement verification")
    }
}

fn release_spectator_resources(mut lease: SpectatorDisplayLease) {
    // Clear the recovery callback slot and verification bit first so no weak
    // upgrade can hold the arrangement lease alive or re-expose isolation while
    // we unwrap and restore the layout.
    lease.isolated_verified.store(false, Ordering::Release);
    lease
        .recovery_slot
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .take();
    let arrangement = lease.arrangement.take();
    let retained = lease.retained;
    match arrangement {
        Some(SpectatorArrangementLease::Live(arr)) => match Arc::try_unwrap(arr) {
            Ok(owned) => owned.end(retained),
            Err(shared) => {
                drop(shared);
                drop(retained);
            }
        },
        #[cfg(test)]
        Some(SpectatorArrangementLease::Test(_)) => {
            drop(retained);
        }
        None => {
            drop(retained);
        }
    }
}

/// Host stream backend implementing [`HostMcpBackend`] against [`Host`].
pub struct StreamMcpBackend {
    host: Arc<Host>,
    endpoint: RwLock<String>,
    allow_dev: AtomicBool,
    watchdog_swept: AtomicBool,
    spectator_lease: Mutex<Option<SpectatorDisplayLease>>,
}

impl StreamMcpBackend {
    /// Creates a new backend bound to `host`.
    pub fn new(host: Arc<Host>) -> Self {
        Self {
            host,
            endpoint: RwLock::new(default_host_endpoint()),
            allow_dev: AtomicBool::new(false),
            watchdog_swept: AtomicBool::new(false),
            spectator_lease: Mutex::new(None),
        }
    }

    fn set_runtime_metadata(&self, endpoint: String, allow_dev: bool) {
        *self
            .endpoint
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = endpoint;
        self.allow_dev.store(allow_dev, Ordering::Release);
    }

    fn mark_watchdog_sweep(&self) {
        self.watchdog_swept.store(true, Ordering::Release);
    }

    fn active_session(&self) -> Option<Arc<crate::state::Session>> {
        let sessions = self
            .host
            .sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        sessions.active.values().next().cloned()
    }

    fn spectator_lease_info(&self) -> Option<SpectatorDisplayLeaseInfo> {
        let guard = self
            .spectator_lease
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_ref().map(SpectatorDisplayLease::info)
    }

    fn has_any_spectator_display(&self) -> bool {
        self.spectator_lease
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
    }

    fn drop_spectator_lease(&self, display_id: Option<&str>) {
        let removed = {
            let mut guard = self
                .spectator_lease
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let matches = match (guard.as_ref(), display_id) {
                (Some(current), Some(expected)) => current.display_id == expected,
                (Some(_), None) => true,
                (None, _) => false,
            };
            if matches { guard.take() } else { None }
        };
        // Drop the isolated arrangement lease and Retained display outside the mutex.
        if let Some(lease) = removed {
            tracing::info!(
                display_id = %lease.display_id,
                verified_isolated = lease.is_verified(),
                "released MCP spectator virtual display lease"
            );
            release_spectator_resources(lease);
        }
    }

    fn session_uses_virtual_display(session: &crate::state::Session) -> bool {
        let prep = session
            .launch
            .preparation
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        prep.as_ref()
            .is_some_and(|p| p.prepared().on_virtual_display())
    }
}

impl Drop for StreamMcpBackend {
    fn drop(&mut self) {
        self.drop_spectator_lease(None);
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
        let spectator = self.spectator_lease_info().filter(|lease| lease.isolated);
        let Some(session) = active else {
            let (w, h, display_id, isolated) = match spectator {
                Some(lease) => (lease.width, lease.height, Some(lease.display_id), true),
                None => (0, 0, None, false),
            };
            return (
                false,
                mode,
                None,
                DisplayGeometry {
                    stream_width: w,
                    stream_height: h,
                    logical_width: w,
                    logical_height: h,
                    dpi_scale: 1.0,
                    display_id,
                    spectator_isolated: isolated,
                },
            );
        };
        let (w, h) = (session.config.width, session.config.height);
        let active_app = (session.launch.app_id != 0).then(|| session.launch.app_id.to_string());
        let (display_id, spectator_isolated) = match spectator {
            Some(lease) => (Some(lease.display_id), true),
            None => (None, false),
        };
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
                display_id,
                spectator_isolated,
            },
        )
    }

    fn bridge_info(&self) -> Option<BridgeInfo> {
        let endpoint = self
            .endpoint
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let allow_dev = self.allow_dev.load(Ordering::Acquire);
        let mut capabilities = vec!["session_status".to_owned(), "agent_control".to_owned()];
        if allow_dev {
            capabilities.extend([
                "dev_telemetry".to_owned(),
                "dev_logs".to_owned(),
                "dev_config_get".to_owned(),
                "dev_watchdogs".to_owned(),
            ]);
        }
        #[cfg(windows)]
        {
            capabilities.extend([
                "clipboard_get".to_owned(),
                "clipboard_set".to_owned(),
                "release_held".to_owned(),
            ]);
            if butterpollo_win_display::display::virtual_display_available() {
                capabilities.push("spectator_virtual_display".to_owned());
            }
        }
        Some(BridgeInfo {
            target: McpTarget::Host,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            build_sha: option_env!("RUBYLIGHT_BUILD_SHA").map(str::to_owned),
            run_id: std::env::var("RUBYLIGHT_RUN_ID")
                .ok()
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    std::env::var("RUBYLIGHT_MCP_RUN_ID")
                        .ok()
                        .filter(|s| !s.is_empty())
                }),
            session_id: self.active_session().map(|s| s.launch.id.clone()),
            capabilities,
            effective_guard_config: None,
            endpoint,
        })
    }

    fn request_spectator_display(&self) -> Result<SpectatorDisplayLeaseInfo, McpIpcError> {
        #[cfg(windows)]
        {
            if let Some(existing) = self.spectator_lease_info().filter(|lease| lease.isolated) {
                return Ok(existing);
            }
            if !butterpollo_win_display::display::virtual_display_available() {
                return Err(McpIpcError::new(
                    McpErrorCode::Unsupported,
                    "virtual display driver is not installed or unavailable for spectator isolation",
                ));
            }
            let (width, height, fps) = self
                .active_session()
                .map(|s| {
                    (
                        s.config.width.max(640),
                        s.config.height.max(480),
                        s.config.fps.clamp(30, 120),
                    )
                })
                .unwrap_or((1280, 720, 60));
            let lease_id = format!("mcp-spectator-{}", uuid::Uuid::new_v4());
            let _com = butterpollo_win_graphics::capture::ComGuard::new().map_err(|err| {
                McpIpcError::new(
                    McpErrorCode::Internal,
                    format!("failed to initialize COM for spectator virtual display: {err}"),
                )
            })?;
            // Snapshot pre-creation display topology so Arrangement::Isolated can restore cleanly.
            let original = butterpollo_win_display::display::Snapshot::capture().map_err(|err| {
                McpIpcError::new(
                    McpErrorCode::Internal,
                    format!(
                        "failed to snapshot display topology before spectator display creation: {err}"
                    ),
                )
            })?;
            let recovery_slot: SpectatorRecoverySlot = Arc::new(Mutex::new(None));
            let recovery_ref = Arc::clone(&recovery_slot);
            let isolated_verified = Arc::new(AtomicBool::new(false));
            let recovery_verified = Arc::clone(&isolated_verified);
            let host_weak = Arc::downgrade(&self.host);
            let rate = butterpollo_media_policy::framegen::Rate(fps.checked_mul(1000).ok_or_else(
                || McpIpcError::new(McpErrorCode::Invalid, "spectator display refresh overflow"),
            )?);
            let retained = Arc::new(
                butterpollo_win_display::display::Retained::create_options(
                    &lease_id,
                    width,
                    height,
                    rate,
                    false,
                    &butterpollo_win_display::display::VirtualOptions::default(),
                    Some(Box::new(move || {
                        let pair = {
                            let slot = recovery_ref
                                .lock()
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                            recovery_verified.store(false, Ordering::Release);
                            slot.as_ref().and_then(|(lease_w, disp_w)| {
                                Some((lease_w.upgrade()?, disp_w.upgrade()?))
                            })
                        };
                        let Some((lease, disp)) = pair else {
                            return Ok(());
                        };
                        run_spectator_recovery_step(&recovery_verified, || {
                            let output = disp.current_output();
                            let retained_outputs = host_weak
                                .upgrade()
                                .map(|h| crate::remote_display::outputs(&h))
                                .unwrap_or_default();
                            lease.reapply(&output, &retained_outputs)?;
                            let topology_verified = (|| -> anyhow::Result<bool> {
                                let current_nodes =
                                    butterpollo_win_display::display::Topology::query()?.nodes()?;
                                let monitors = butterpollo_win_display::display::monitors()?;
                                Ok(lease.matches_current(
                                    &current_nodes,
                                    &monitors,
                                    &output,
                                    &retained_outputs,
                                ))
                            })()
                            .unwrap_or(false);
                            let verified =
                                verify_isolated_placement(lease.arrangement(), topology_verified);
                            if !verified {
                                tracing::warn!(
                                    display_id = %output,
                                    arrangement = ?lease.arrangement(),
                                    topology_verified,
                                    "spectator virtual display recovery could not re-verify Arrangement::Isolated; isolation remains invalidated"
                                );
                            }
                            Ok(verified)
                        })
                    })),
                )
                .map_err(|err| {
                    McpIpcError::new(
                        McpErrorCode::Internal,
                        format!("failed to create isolated spectator virtual display: {err}"),
                    )
                })?,
            );
            let display_id = retained.current_output();
            let retained_outputs = crate::remote_display::outputs(&self.host);
            let arrangement_lease =
                match butterpollo_win_display::display_arrangement::Lease::acquire(
                    &display_id,
                    butterpollo_media_policy::display_policy::Arrangement::Isolated,
                    &retained_outputs,
                    true,
                    Some(original),
                    &lease_id,
                ) {
                    Ok(lease) => lease,
                    Err(err) => {
                        drop(retained);
                        return Err(McpIpcError::new(
                            McpErrorCode::Internal,
                            format!(
                                "failed to acquire isolated display arrangement lease for spectator display: {err}"
                            ),
                        ));
                    }
                };
            let topology_verified = (|| -> anyhow::Result<bool> {
                let current_nodes = butterpollo_win_display::display::Topology::query()?.nodes()?;
                let monitors = butterpollo_win_display::display::monitors()?;
                Ok(arrangement_lease.matches_current(
                    &current_nodes,
                    &monitors,
                    &display_id,
                    &retained_outputs,
                ))
            })()
            .unwrap_or(false);
            if !verify_isolated_placement(arrangement_lease.arrangement(), topology_verified) {
                let actual = arrangement_lease.arrangement();
                tracing::warn!(
                    display_id = %display_id,
                    arrangement = ?actual,
                    topology_verified,
                    "spectator virtual display could not be verified in Arrangement::Isolated; releasing display"
                );
                arrangement_lease.end(retained);
                return Err(McpIpcError::new(
                    McpErrorCode::Internal,
                    "spectator virtual display failed isolated arrangement verification",
                ));
            }
            let arrangement_arc = Arc::new(arrangement_lease);
            {
                let mut slot = recovery_slot
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                *slot = Some((Arc::downgrade(&arrangement_arc), Arc::downgrade(&retained)));
                isolated_verified.store(true, Ordering::Release);
            }
            let info = SpectatorDisplayLeaseInfo {
                display_id: display_id.clone(),
                width,
                height,
                dpi_scale_pct: 100,
                isolated: isolated_verified.load(Ordering::Acquire),
            };
            let lease_entry = SpectatorDisplayLease {
                display_id: display_id.clone(),
                retained,
                arrangement: Some(SpectatorArrangementLease::Live(arrangement_arc)),
                isolated_verified,
                recovery_slot,
            };
            let previous = {
                let mut guard = self
                    .spectator_lease
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                guard.replace(lease_entry)
            };
            if let Some(old) = previous {
                release_spectator_resources(old);
            }
            tracing::info!(
                display_id = %display_id,
                width,
                height,
                fps,
                "acquired verified isolated MCP spectator virtual display lease"
            );
            Ok(info)
        }
        #[cfg(not(windows))]
        {
            Err(McpIpcError::new(
                McpErrorCode::Unsupported,
                "spectator virtual display requires Windows virtual display driver",
            ))
        }
    }

    fn release_spectator_display(&self, display_id: &str) {
        self.drop_spectator_lease(Some(display_id));
    }

    fn spectator_isolation_verified(&self) -> Option<bool> {
        Some(
            self.spectator_lease_info()
                .is_some_and(|lease| lease.isolated),
        )
    }

    fn capture_frame_rgba(&self) -> Result<(u32, u32, Vec<u8>, u64), McpIpcError> {
        Err(McpIpcError::new(
            McpErrorCode::Unsupported,
            "host screen capture adapter is not attached; connect to Nightjar Desktop for capture",
        ))
    }

    fn inject_mouse(
        &self,
        _req: &MouseActionReq,
        _geom: &DisplayGeometry,
    ) -> Result<(), McpIpcError> {
        Err(McpIpcError::new(
            McpErrorCode::Unsupported,
            "host input injection adapter is not attached; connect to Nightjar Desktop for input",
        ))
    }

    fn inject_text(&self, _text: &str) -> Result<(), McpIpcError> {
        Err(McpIpcError::new(
            McpErrorCode::Unsupported,
            "host input injection adapter is not attached; connect to Nightjar Desktop for input",
        ))
    }

    fn inject_hotkey(&self, _keys: &[String]) -> Result<(), McpIpcError> {
        Err(McpIpcError::new(
            McpErrorCode::Unsupported,
            "host input injection adapter is not attached; connect to Nightjar Desktop for input",
        ))
    }

    fn release_held(&self, release: &HeldRelease) {
        if release.is_empty() {
            return;
        }
        #[cfg(windows)]
        {
            let (sent, expected, unmapped_keys) = windows_release::release_inputs(release);
            if sent < expected || !unmapped_keys.is_empty() {
                tracing::warn!(
                    sent,
                    expected,
                    unmapped = ?unmapped_keys,
                    keys = release.keys.len(),
                    buttons = release.buttons.len(),
                    "MCP guard released held inputs with partial completion"
                );
            } else {
                tracing::info!(
                    sent,
                    keys = release.keys.len(),
                    buttons = release.buttons.len(),
                    "MCP guard released held inputs"
                );
            }
        }
        #[cfg(not(windows))]
        {
            tracing::warn!(
                keys = release.keys.len(),
                buttons = release.buttons.len(),
                "MCP guard requested release of held inputs on non-Windows host"
            );
        }
    }

    fn clipboard_get(&self) -> Result<Option<String>, McpIpcError> {
        #[cfg(windows)]
        {
            butterpollo_win_io::clipboard::read()
                .map(|text| (!text.is_empty()).then_some(text))
                .map_err(|err| {
                    McpIpcError::new(
                        McpErrorCode::Internal,
                        format!("host clipboard read failed: {err}"),
                    )
                })
        }
        #[cfg(not(windows))]
        {
            Err(McpIpcError::new(
                McpErrorCode::Unsupported,
                "host clipboard is only available on Windows",
            ))
        }
    }

    fn clipboard_set(&self, text: &str) -> Result<(), McpIpcError> {
        #[cfg(windows)]
        {
            butterpollo_win_io::clipboard::write(text).map_err(|err| {
                McpIpcError::new(
                    McpErrorCode::Internal,
                    format!("host clipboard write failed: {err}"),
                )
            })
        }
        #[cfg(not(windows))]
        {
            let _ = text;
            Err(McpIpcError::new(
                McpErrorCode::Unsupported,
                "host clipboard is only available on Windows",
            ))
        }
    }

    fn on_panic_kill_switch(&self) {
        self.drop_spectator_lease(None);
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
                "spectator_lease_active": self
                    .spectator_lease_info()
                    .is_some_and(|lease| lease.isolated),
                "watchdog_swept": self.watchdog_swept.load(Ordering::Acquire),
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
        let active_session = self.active_session();
        let has_session = active_session.is_some();
        let retained_monitors = !self
            .host
            .monitors
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_empty();
        let spectator_held = self.has_any_spectator_display();
        let session_virtual = active_session
            .as_deref()
            .is_some_and(Self::session_uses_virtual_display);
        let orphaned_app_display = !has_session
            && self
                .host
                .app_display
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .values()
                .any(|(ready, _)| !ready.kept_for_reconnect() && ready.active_streams() == 0);
        let audio_route_active = self
            .host
            .app_audio
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some();
        WatchdogReport {
            virtual_display_active: retained_monitors || spectator_held || session_virtual,
            virtual_display_orphaned: orphaned_app_display,
            audio_route_active,
            audio_restored_cleanly: !audio_route_active || has_session,
            held_keys_count: 0,
            held_buttons_count: 0,
            agent_watchdog_ok: self.watchdog_swept.load(Ordering::Acquire)
                && !self.host.stop.load(Ordering::Acquire),
        }
    }
}

enum BridgeServerHandle {
    #[cfg(unix)]
    Unix(butterpollo_session::mcp_bridge::UnixMcpBridgeServer),
    #[cfg(windows)]
    WindowsPipe(windows_pipe::WindowsNamedPipeMcpServer),
}

impl BridgeServerHandle {
    fn shutdown(self) {
        match self {
            #[cfg(unix)]
            Self::Unix(server) => server.shutdown(),
            #[cfg(windows)]
            Self::WindowsPipe(server) => server.shutdown(),
        }
    }
}

/// High-level host stream wrapper around [`HostMcpDispatcher`] and its local
/// IPC server handle.
pub struct StreamMcpBridge {
    backend: Arc<StreamMcpBackend>,
    dispatcher: Arc<HostMcpDispatcher>,
    server: Mutex<Option<BridgeServerHandle>>,
    endpoint: String,
    watchdog_stop: Arc<AtomicBool>,
    watchdog_thread: Mutex<Option<std::thread::JoinHandle<()>>>,
    server_running: AtomicBool,
    panic_hotkey_registered: Arc<AtomicBool>,
    hotkey_spec: Mutex<Option<String>>,
    #[cfg(windows)]
    hotkey_handle: Mutex<Option<windows_hotkey::PanicHotkeyHandle>>,
}

impl StreamMcpBridge {
    /// Creates a bridge with explicit guard configuration and dev-profile opt-in.
    /// When `allow_dev` is `true`, enables the opt-in tracing ring buffer in
    /// [`crate::logging`].
    pub fn new(host: Arc<Host>, config: AgentGuardConfig, allow_dev: bool) -> Self {
        if allow_dev {
            logging::set_dev_log_ring_enabled(true);
        }
        let endpoint = default_host_endpoint();
        let backend = Arc::new(StreamMcpBackend::new(host));
        backend.set_runtime_metadata(endpoint.clone(), allow_dev);
        let dispatcher = Arc::new(HostMcpDispatcher::new(
            config,
            Arc::clone(&backend) as Arc<dyn HostMcpBackend>,
            allow_dev,
        ));
        Self {
            backend,
            dispatcher,
            server: Mutex::new(None),
            endpoint,
            watchdog_stop: Arc::new(AtomicBool::new(false)),
            watchdog_thread: Mutex::new(None),
            server_running: AtomicBool::new(false),
            panic_hotkey_registered: Arc::new(AtomicBool::new(false)),
            hotkey_spec: Mutex::new(None),
            #[cfg(windows)]
            hotkey_handle: Mutex::new(None),
        }
    }

    /// Creates a fail-closed bridge (agent control disabled, dev profile disabled,
    /// tracing ring untouched).
    pub fn disabled(host: Arc<Host>) -> Self {
        let endpoint = default_host_endpoint();
        let backend = Arc::new(StreamMcpBackend::new(host));
        backend.set_runtime_metadata(endpoint.clone(), false);
        let dispatcher = Arc::new(HostMcpDispatcher::disabled(
            Arc::clone(&backend) as Arc<dyn HostMcpBackend>
        ));
        Self {
            backend,
            dispatcher,
            server: Mutex::new(None),
            endpoint,
            watchdog_stop: Arc::new(AtomicBool::new(false)),
            watchdog_thread: Mutex::new(None),
            server_running: AtomicBool::new(false),
            panic_hotkey_registered: Arc::new(AtomicBool::new(false)),
            hotkey_spec: Mutex::new(None),
            #[cfg(windows)]
            hotkey_handle: Mutex::new(None),
        }
    }

    /// Starts the platform-appropriate local IPC server (owner-only Windows
    /// named pipe or `0700`/`0600` Unix domain socket), global panic hotkey
    /// listener (on Windows), and watchdog sweep thread.
    pub fn start_server(
        host: Arc<Host>,
        config: AgentGuardConfig,
        allow_dev: bool,
        endpoint_override: Option<std::path::PathBuf>,
    ) -> Result<Arc<Self>, McpIpcError> {
        let resolved_endpoint = endpoint_override
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(default_host_endpoint);
        if allow_dev {
            logging::set_dev_log_ring_enabled(true);
        }
        let hotkey_enabled = config.enabled;
        let panic_hotkey = config.panic_hotkey.clone();
        let backend = Arc::new(StreamMcpBackend::new(Arc::clone(&host)));
        backend.set_runtime_metadata(resolved_endpoint.clone(), allow_dev);
        let dispatcher = Arc::new(HostMcpDispatcher::new(
            config,
            Arc::clone(&backend) as Arc<dyn HostMcpBackend>,
            allow_dev,
        ));

        #[cfg(windows)]
        let server_handle = {
            let server = windows_pipe::WindowsNamedPipeMcpServer::bind(
                &resolved_endpoint,
                Arc::clone(&dispatcher),
            )?;
            BridgeServerHandle::WindowsPipe(server)
        };
        #[cfg(unix)]
        let server_handle = {
            let server = butterpollo_session::mcp_bridge::UnixMcpBridgeServer::bind(
                &resolved_endpoint,
                Arc::clone(&dispatcher),
            )
            .map_err(|err| {
                McpIpcError::new(
                    McpErrorCode::Internal,
                    format!("failed to bind host MCP Unix socket {resolved_endpoint}: {err}"),
                )
            })?;
            BridgeServerHandle::Unix(server)
        };

        let watchdog_stop = Arc::new(AtomicBool::new(false));
        let stop_flag = Arc::clone(&watchdog_stop);
        let sweep_backend = Arc::clone(&backend);
        let sweep_dispatcher = Arc::clone(&dispatcher);
        let watchdog_thread = std::thread::Builder::new()
            .name("rubylight-mcp-watchdog".to_owned())
            .spawn(move || {
                while !stop_flag.load(Ordering::Acquire) {
                    let _ = sweep_dispatcher.sweep_watchdog(unix_time_ms());
                    sweep_backend.mark_watchdog_sweep();
                    std::thread::sleep(std::time::Duration::from_millis(500));
                }
            })
            .ok();

        let bridge = Arc::new(Self {
            backend,
            dispatcher,
            server: Mutex::new(Some(server_handle)),
            endpoint: resolved_endpoint.clone(),
            watchdog_stop,
            watchdog_thread: Mutex::new(watchdog_thread),
            server_running: AtomicBool::new(true),
            panic_hotkey_registered: Arc::new(AtomicBool::new(false)),
            hotkey_spec: Mutex::new(None),
            #[cfg(windows)]
            hotkey_handle: Mutex::new(None),
        });
        bridge.sync_panic_hotkey(hotkey_enabled, &panic_hotkey);
        install_bridge(&host, Arc::clone(&bridge));
        tracing::info!(
            endpoint = %resolved_endpoint,
            allow_dev,
            panic_hotkey_registered = bridge.panic_hotkey_registered(),
            "host MCP bridge started"
        );
        Ok(bridge)
    }

    fn sync_panic_hotkey(&self, enabled: bool, spec: &str) {
        let desired = enabled
            .then(|| spec.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let mut current_spec = self
            .hotkey_spec
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if *current_spec == desired {
            return;
        }
        *current_spec = desired.clone();
        drop(current_spec);

        #[cfg(windows)]
        {
            // Unregister any previous global hotkey before attempting the new one.
            let prev = self
                .hotkey_handle
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            drop(prev);
            self.panic_hotkey_registered.store(false, Ordering::Release);

            if let Some(hotkey) = desired {
                let dispatcher = Arc::clone(&self.dispatcher);
                let handle = windows_hotkey::PanicHotkeyHandle::register(
                    &hotkey,
                    Arc::new(move || {
                        let _ = dispatcher.trigger_panic_kill_switch(unix_time_ms());
                    }),
                );
                let registered = handle.is_some();
                self.panic_hotkey_registered
                    .store(registered, Ordering::Release);
                *self
                    .hotkey_handle
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = handle;
            }
        }
        #[cfg(not(windows))]
        {
            let _ = desired;
            self.panic_hotkey_registered.store(false, Ordering::Release);
        }
    }

    /// Returns whether the configured global panic shortcut (e.g. `Ctrl+Alt+Esc`)
    /// is currently registered with the OS.
    pub fn panic_hotkey_registered(&self) -> bool {
        self.panic_hotkey_registered.load(Ordering::Acquire)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_panic_hotkey_registered_for_test(&self, registered: bool) {
        self.panic_hotkey_registered
            .store(registered, Ordering::Release);
    }

    /// Returns the resolved IPC endpoint path (pipe or Unix socket).
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// Updates guardrail configuration live, releasing held inputs and spectator
    /// lease if disabled and re-syncing the global panic hotkey when running.
    pub fn update_config(&self, config: AgentGuardConfig) -> HeldRelease {
        let enabled = config.enabled;
        let panic_hotkey = config.panic_hotkey.clone();
        let held = self.dispatcher.update_config(config);
        if self.server_running.load(Ordering::Acquire) {
            self.sync_panic_hotkey(enabled, &panic_hotkey);
        }
        held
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

    /// Immediately takes over control for the local human operator: releases
    /// held inputs, drops any spectator lease, kills agent control, and
    /// interrupts [`crate::workstation::WorkstationRuntime`] when present.
    pub fn human_takeover(&self, now_ms: u64) -> HeldRelease {
        self.trigger_panic_kill_switch(now_ms)
    }

    /// Triggers the panic kill switch, releasing held inputs and interrupting
    /// [`crate::workstation::WorkstationRuntime`] when present.
    pub fn trigger_panic_kill_switch(&self, now_ms: u64) -> HeldRelease {
        self.dispatcher.trigger_panic_kill_switch(now_ms)
    }

    /// Approves a pending agent control request from the trusted local UI.
    pub fn approve_local(&self, now_ms: u64) -> Result<AgentState, McpIpcError> {
        self.dispatcher.approve_local(now_ms)
    }

    /// Denies a pending or active agent session from the trusted local UI.
    pub fn deny_local(&self, now_ms: u64) -> HeldRelease {
        self.dispatcher.deny_local(now_ms)
    }

    /// Resets the panic kill switch from the trusted local UI.
    pub fn reset_kill_local(&self) {
        self.dispatcher.reset_kill_local();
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

    /// Cleanly stops the IPC server, global panic hotkey, watchdog thread, and
    /// any held spectator lease.
    pub fn shutdown(&self) {
        self.server_running.store(false, Ordering::Release);
        self.watchdog_stop.store(true, Ordering::Release);
        self.panic_hotkey_registered.store(false, Ordering::Release);
        *self
            .hotkey_spec
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
        #[cfg(windows)]
        {
            if let Some(handle) = self
                .hotkey_handle
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take()
            {
                drop(handle);
            }
        }
        if let Some(handle) = self
            .server
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            handle.shutdown();
        }
        if let Some(join) = self
            .watchdog_thread
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
        {
            let _ = join.join();
        }
        let _ = self.dispatcher.on_client_disconnect(unix_time_ms());
        self.backend.drop_spectator_lease(None);
    }
}

impl Drop for StreamMcpBridge {
    fn drop(&mut self) {
        self.shutdown();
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

/// Real Win32 `SendInput` release helper emitting only explicit KEYUP /
/// MOUSEEVENTF_*UP events for held inputs tracked by `AgentGuard`.
#[cfg(windows)]
mod windows_release {
    use rubylight_native_api::mcp_ipc::{HeldRelease, MouseButton};

    const INPUT_MOUSE: u32 = 0;
    const INPUT_KEYBOARD: u32 = 1;
    const KEYEVENTF_KEYUP: u32 = 0x0002;
    const MOUSEEVENTF_LEFTUP: u32 = 0x0004;
    const MOUSEEVENTF_RIGHTUP: u32 = 0x0010;
    const MOUSEEVENTF_MIDDLEUP: u32 = 0x0040;
    const MOUSEEVENTF_XUP: u32 = 0x0100;
    const XBUTTON1: u32 = 0x0001;
    const XBUTTON2: u32 = 0x0002;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MouseInput {
        dx: i32,
        dy: i32,
        mouse_data: u32,
        dw_flags: u32,
        time: u32,
        dw_extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct KeybdInput {
        w_vk: u16,
        w_scan: u16,
        dw_flags: u32,
        time: u32,
        dw_extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct HardwareInput {
        u_msg: u32,
        w_param_l: u16,
        w_param_h: u16,
    }

    #[repr(C)]
    union InputUnion {
        mi: MouseInput,
        ki: KeybdInput,
        hi: HardwareInput,
    }

    #[repr(C)]
    struct Input {
        r#type: u32,
        u: InputUnion,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SendInput(c_inputs: u32, p_inputs: *const Input, cb_size: i32) -> u32;
    }

    fn vk_from_name(name: &str) -> Option<u16> {
        super::vk_from_key_name(name)
    }

    pub(super) fn release_inputs(release: &HeldRelease) -> (u32, u32, Vec<String>) {
        let mut inputs = Vec::with_capacity(release.buttons.len() + release.keys.len());
        let mut unmapped_keys = Vec::new();

        for button in &release.buttons {
            let (dw_flags, mouse_data) = match button {
                MouseButton::Left => (MOUSEEVENTF_LEFTUP, 0),
                MouseButton::Right => (MOUSEEVENTF_RIGHTUP, 0),
                MouseButton::Middle => (MOUSEEVENTF_MIDDLEUP, 0),
                MouseButton::X1 => (MOUSEEVENTF_XUP, XBUTTON1),
                MouseButton::X2 => (MOUSEEVENTF_XUP, XBUTTON2),
            };
            inputs.push(Input {
                r#type: INPUT_MOUSE,
                u: InputUnion {
                    mi: MouseInput {
                        dx: 0,
                        dy: 0,
                        mouse_data,
                        dw_flags,
                        time: 0,
                        dw_extra_info: 0,
                    },
                },
            });
        }

        for key in &release.keys {
            if let Some(vk) = vk_from_name(key) {
                inputs.push(Input {
                    r#type: INPUT_KEYBOARD,
                    u: InputUnion {
                        ki: KeybdInput {
                            w_vk: vk,
                            w_scan: 0,
                            dw_flags: KEYEVENTF_KEYUP,
                            time: 0,
                            dw_extra_info: 0,
                        },
                    },
                });
            } else {
                unmapped_keys.push(key.clone());
            }
        }

        if inputs.is_empty() {
            return (0, 0, unmapped_keys);
        }
        let expected = inputs.len() as u32;
        // SAFETY: `inputs` is a valid contiguous slice of `Input` structs sized
        // identically to Win32 `INPUT`.
        let sent = unsafe {
            SendInput(
                expected,
                inputs.as_ptr(),
                std::mem::size_of::<Input>() as i32,
            )
        };
        (sent, expected, unmapped_keys)
    }
}

/// Real owner-only Windows named-pipe server using `default_host_endpoint()`,
/// `PIPE_REJECT_REMOTE_CLIENTS`, `FILE_FLAG_FIRST_PIPE_INSTANCE`, and a
/// protected DACL restricted to `SYSTEM` and the signed-in user SID.
#[cfg(windows)]
pub mod windows_pipe {
    use super::*;
    use std::ffi::c_void;
    use std::time::Duration;

    use rubylight_native_api::mcp_ipc::{MAX_IPC_REQUEST_BYTES, McpIpcResponse};

    /// Dedicated legacy prefix retained for compatibility probes.
    pub const MCP_PIPE_PREFIX: &str = r"\\.\pipe\Rubylight.Mcp.";

    const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;
    const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
    const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
    const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
    const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
    const PIPE_NOWAIT: u32 = 0x0000_0001;
    const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
    const SDDL_REVISION_1: u32 = 1;
    const ERROR_BROKEN_PIPE: u32 = 109;
    const ERROR_NO_DATA: u32 = 232;
    const ERROR_PIPE_CONNECTED: u32 = 535;
    const ERROR_PIPE_LISTENING: u32 = 536;
    const ERROR_PIPE_NOT_CONNECTED: u32 = 233;
    const PIPE_BUFFER_BYTES: u32 = 64 * 1024;
    const ACCEPT_POLL_INTERVAL: Duration = Duration::from_millis(15);
    const CLIENT_POLL_INTERVAL: Duration = Duration::from_millis(5);

    #[repr(C)]
    struct SecurityAttributes {
        n_length: u32,
        lp_security_descriptor: *mut c_void,
        b_inherit_handle: i32,
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            string_security_descriptor: *const u16,
            string_sd_revision: u32,
            security_descriptor: *mut *mut c_void,
            security_descriptor_size: *mut u32,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateNamedPipeW(
            lp_name: *const u16,
            dw_open_mode: u32,
            dw_pipe_mode: u32,
            n_max_instances: u32,
            n_out_buffer_size: u32,
            n_in_buffer_size: u32,
            n_default_time_out: u32,
            lp_security_attributes: *const SecurityAttributes,
        ) -> *mut c_void;
        fn ConnectNamedPipe(h_named_pipe: *mut c_void, lp_overlapped: *mut c_void) -> i32;
        fn DisconnectNamedPipe(h_named_pipe: *mut c_void) -> i32;
        fn PeekNamedPipe(
            h_named_pipe: *mut c_void,
            lp_buffer: *mut c_void,
            n_buffer_size: u32,
            lp_bytes_read: *mut u32,
            lp_total_bytes_avail: *mut u32,
            lp_bytes_left_this_message: *mut u32,
        ) -> i32;
        fn ReadFile(
            h_file: *mut c_void,
            lp_buffer: *mut c_void,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
        fn WriteFile(
            h_file: *mut c_void,
            lp_buffer: *const c_void,
            n_number_of_bytes_to_write: u32,
            lp_number_of_bytes_written: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
        fn FlushFileBuffers(h_file: *mut c_void) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
        fn GetLastError() -> u32;
    }

    struct OwnedPipe(*mut c_void);
    // SAFETY: Win32 named-pipe handles are process-global kernel objects safe to
    // transfer exclusively to a single server thread.
    unsafe impl Send for OwnedPipe {}

    impl Drop for OwnedPipe {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 != INVALID_HANDLE_VALUE {
                // SAFETY: `self.0` is uniquely owned and closed once here.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    struct OwnedDescriptor(*mut c_void);

    impl Drop for OwnedDescriptor {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by `ConvertStringSecurityDescriptorToSecurityDescriptorW`.
                unsafe {
                    let _ = LocalFree(self.0);
                }
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Validates a local Windows named-pipe path.
    pub fn validate_pipe_path(path: &str) -> Result<(), McpIpcError> {
        if !path.starts_with(r"\\.\pipe\")
            || path.len() <= r"\\.\pipe\".len()
            || path.contains('\0')
        {
            return Err(McpIpcError::new(
                McpErrorCode::Invalid,
                format!("invalid Windows MCP named-pipe path: {path}"),
            ));
        }
        Ok(())
    }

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

    fn create_owner_only_pipe(path: &str) -> Result<OwnedPipe, McpIpcError> {
        validate_pipe_path(path)?;
        let sid = butterpollo_win_io::process::user_sid().ok_or_else(|| {
            McpIpcError::new(
                McpErrorCode::Internal,
                "cannot resolve signed-in user SID for owner-only MCP named pipe",
            )
        })?;
        // Protected DACL matching `butterpollo_win_io::ipc`: SYSTEM full control,
        // exact signed-in user read/write only; no anonymous or remote access.
        let sddl = to_wide(&format!("D:P(A;;GA;;;SY)(A;;GRGW;;;{sid})"));
        let mut raw_sd: *mut c_void = std::ptr::null_mut();
        // SAFETY: `sddl` is NUL-terminated and outlives the call; `raw_sd` is
        // immediately wrapped in `OwnedDescriptor` so it is always freed once.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut raw_sd,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || raw_sd.is_null() {
            let err = unsafe { GetLastError() };
            return Err(McpIpcError::new(
                McpErrorCode::Internal,
                format!("ConvertStringSecurityDescriptorToSecurityDescriptorW failed: {err}"),
            ));
        }
        let descriptor = OwnedDescriptor(raw_sd);
        let sa = SecurityAttributes {
            n_length: std::mem::size_of::<SecurityAttributes>() as u32,
            lp_security_descriptor: descriptor.0,
            b_inherit_handle: 0,
        };
        let wide_name = to_wide(path);
        // SAFETY: `wide_name` and `sa` (plus its security descriptor) stay alive
        // throughout `CreateNamedPipeW`. The returned handle is owned once.
        let handle = unsafe {
            CreateNamedPipeW(
                wide_name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                PIPE_BUFFER_BYTES,
                PIPE_BUFFER_BYTES,
                0,
                &sa,
            )
        };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            let err = unsafe { GetLastError() };
            return Err(McpIpcError::new(
                McpErrorCode::Internal,
                format!("CreateNamedPipeW({path}) failed with Win32 error {err}"),
            ));
        }
        Ok(OwnedPipe(handle))
    }

    /// Live Windows named-pipe server serving newline-delimited JSON requests
    /// to a [`HostMcpDispatcher`].
    pub struct WindowsNamedPipeMcpServer {
        pipe_path: String,
        shutdown: Arc<AtomicBool>,
        worker: Option<std::thread::JoinHandle<()>>,
    }

    impl WindowsNamedPipeMcpServer {
        /// Creates the owner-only named pipe at `pipe_path` and starts serving.
        pub fn bind(
            pipe_path: &str,
            dispatcher: Arc<HostMcpDispatcher>,
        ) -> Result<Self, McpIpcError> {
            let pipe = create_owner_only_pipe(pipe_path)?;
            let shutdown = Arc::new(AtomicBool::new(false));
            let worker_shutdown = Arc::clone(&shutdown);
            let path_owned = pipe_path.to_owned();
            let worker = std::thread::Builder::new()
                .name("rubylight-mcp-pipe".to_owned())
                .spawn(move || serve_loop(pipe, dispatcher, worker_shutdown))
                .map_err(|err| {
                    McpIpcError::new(
                        McpErrorCode::Internal,
                        format!("failed to spawn MCP named-pipe thread: {err}"),
                    )
                })?;
            Ok(Self {
                pipe_path: path_owned,
                shutdown,
                worker: Some(worker),
            })
        }

        /// Returns the bound Windows named-pipe path.
        pub fn pipe_path(&self) -> &str {
            &self.pipe_path
        }

        /// Signals shutdown and joins the pipe worker thread.
        pub fn shutdown(mut self) {
            self.stop_inner();
        }

        fn stop_inner(&mut self) {
            self.shutdown.store(true, Ordering::Release);
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }

    impl Drop for WindowsNamedPipeMcpServer {
        fn drop(&mut self) {
            self.stop_inner();
        }
    }

    fn serve_loop(pipe: OwnedPipe, dispatcher: Arc<HostMcpDispatcher>, shutdown: Arc<AtomicBool>) {
        while !shutdown.load(Ordering::Acquire) {
            // SAFETY: `pipe.0` is valid and uniquely owned by this thread.
            let connected = unsafe { ConnectNamedPipe(pipe.0, std::ptr::null_mut()) };
            if connected == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_PIPE_LISTENING {
                    std::thread::sleep(ACCEPT_POLL_INTERVAL);
                    continue;
                }
                if err != ERROR_PIPE_CONNECTED {
                    tracing::warn!(win32_error = err, "MCP named-pipe connect failed");
                    std::thread::sleep(ACCEPT_POLL_INTERVAL);
                    continue;
                }
            }

            serve_connected_client(pipe.0, &dispatcher, &shutdown);
            dispatcher.on_client_disconnect(unix_time_ms());
            // SAFETY: `pipe.0` is valid and uniquely owned by this thread.
            unsafe {
                let _ = DisconnectNamedPipe(pipe.0);
            }
        }
    }

    fn serve_connected_client(
        handle: *mut c_void,
        dispatcher: &HostMcpDispatcher,
        shutdown: &AtomicBool,
    ) {
        let mut pending: Vec<u8> = Vec::with_capacity(1024);
        let mut chunk = [0u8; 4096];
        let mut overflow = false;

        while !shutdown.load(Ordering::Acquire) {
            let mut avail: u32 = 0;
            // SAFETY: `handle` is live and `avail` is a writable local.
            let peek_ok = unsafe {
                PeekNamedPipe(
                    handle,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut avail,
                    std::ptr::null_mut(),
                )
            };
            if peek_ok == 0 {
                let err = unsafe { GetLastError() };
                if matches!(err, ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED) {
                    break;
                }
                if err == ERROR_NO_DATA {
                    std::thread::sleep(CLIENT_POLL_INTERVAL);
                    continue;
                }
                break;
            }
            if avail == 0 {
                std::thread::sleep(CLIENT_POLL_INTERVAL);
                continue;
            }

            let to_read = (avail as usize).min(chunk.len()) as u32;
            let mut read: u32 = 0;
            // SAFETY: `chunk` is live and `to_read <= chunk.len()`.
            let read_ok = unsafe {
                ReadFile(
                    handle,
                    chunk.as_mut_ptr().cast(),
                    to_read,
                    &mut read,
                    std::ptr::null_mut(),
                )
            };
            if read_ok == 0 {
                let err = unsafe { GetLastError() };
                if matches!(err, ERROR_NO_DATA) {
                    std::thread::sleep(CLIENT_POLL_INTERVAL);
                    continue;
                }
                break;
            }
            if read == 0 {
                continue;
            }

            for &byte in &chunk[..read as usize] {
                if byte == b'\n' {
                    if overflow {
                        let resp = McpIpcResponse::err(
                            0,
                            McpErrorCode::Invalid,
                            format!("request exceeds {MAX_IPC_REQUEST_BYTES} bytes"),
                        );
                        if let Ok(line) = serde_json::to_string(&resp)
                            && !write_line(handle, &line, shutdown)
                        {
                            return;
                        }
                        overflow = false;
                        pending.clear();
                        continue;
                    }
                    let line_res = std::str::from_utf8(&pending);
                    let reply = match line_res {
                        Ok(s) => {
                            let trimmed = s.trim_end_matches('\r').trim();
                            if trimmed.is_empty() {
                                pending.clear();
                                continue;
                            }
                            dispatcher.handle_json_line(trimmed, unix_time_ms())
                        }
                        Err(_) => {
                            let resp = McpIpcResponse::err(
                                0,
                                McpErrorCode::Invalid,
                                "request must be valid UTF-8",
                            );
                            serde_json::to_string(&resp).unwrap_or_default()
                        }
                    };
                    pending.clear();
                    if !reply.is_empty() && !write_line(handle, &reply, shutdown) {
                        return;
                    }
                } else if !overflow {
                    if pending.len() < MAX_IPC_REQUEST_BYTES {
                        pending.push(byte);
                    } else {
                        overflow = true;
                        pending.clear();
                    }
                }
            }
        }
    }

    fn write_line(handle: *mut c_void, line: &str, shutdown: &AtomicBool) -> bool {
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        let mut offset = 0usize;
        while offset < bytes.len() {
            if shutdown.load(Ordering::Acquire) {
                return false;
            }
            let mut written: u32 = 0;
            let slice = &bytes[offset..];
            // SAFETY: `slice` stays live during `WriteFile`.
            let ok = unsafe {
                WriteFile(
                    handle,
                    slice.as_ptr().cast(),
                    slice.len().min(u32::MAX as usize) as u32,
                    &mut written,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_NO_DATA {
                    std::thread::sleep(CLIENT_POLL_INTERVAL);
                    continue;
                }
                return false;
            }
            if written == 0 {
                std::thread::sleep(CLIENT_POLL_INTERVAL);
                continue;
            }
            offset += written as usize;
        }
        // SAFETY: `handle` is live and uniquely owned by this thread.
        unsafe {
            let _ = FlushFileBuffers(handle);
        }
        true
    }
}

/// Global Windows panic-hotkey listener (`RegisterHotKey` / `UnregisterHotKey`)
/// running on a dedicated Win32 message-pump thread. Handles registration
/// failures (such as a collision with privacy curtain or non-interactive
/// session) visibly with `tracing::warn!` without panicking.
#[cfg(windows)]
mod windows_hotkey {
    use super::parse_panic_hotkey;
    use std::{
        ffi::c_void,
        sync::{Arc, mpsc},
        thread,
        time::Duration,
    };

    /// Distinct from privacy curtain's `0x524C` hotkey identifier.
    const MCP_PANIC_HOTKEY_ID: i32 = 0x524D;
    const WM_QUIT: u32 = 0x0012;
    const WM_HOTKEY: u32 = 0x0312;
    const PM_NOREMOVE: u32 = 0x0000;
    const PM_REMOVE: u32 = 0x0001;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const QS_ALLINPUT: u32 = 0x04FF;
    const WAIT_OBJECT_0: u32 = 0x0000_0000;
    const STARTUP_TIMEOUT: Duration = Duration::from_secs(5);

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Msg {
        hwnd: *mut c_void,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt: Point,
    }

    impl Default for Msg {
        fn default() -> Self {
            Self {
                hwnd: std::ptr::null_mut(),
                message: 0,
                w_param: 0,
                l_param: 0,
                time: 0,
                pt: Point::default(),
            }
        }
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateEventW(
            lp_event_attributes: *const c_void,
            b_manual_reset: i32,
            b_initial_state: i32,
            lp_name: *const u16,
        ) -> *mut c_void;
        fn SetEvent(h_event: *mut c_void) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterHotKey(h_wnd: *mut c_void, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(h_wnd: *mut c_void, id: i32) -> i32;
        fn PeekMessageW(
            lp_msg: *mut Msg,
            h_wnd: *mut c_void,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
            w_remove_msg: u32,
        ) -> i32;
        fn MsgWaitForMultipleObjects(
            n_count: u32,
            p_handles: *const *mut c_void,
            b_wait_all: i32,
            dw_milliseconds: u32,
            dw_wake_mask: u32,
        ) -> u32;
    }

    struct ShutdownEvent(*mut c_void);

    impl ShutdownEvent {
        fn new() -> Option<Self> {
            // SAFETY: unnamed manual-reset event, initially nonsignaled.
            let handle = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
            if handle.is_null() {
                None
            } else {
                Some(Self(handle))
            }
        }

        fn set(&self) {
            // SAFETY: `self.0` stays open until the last `Arc<ShutdownEvent>` drops.
            unsafe {
                let _ = SetEvent(self.0);
            }
        }
    }

    impl Drop for ShutdownEvent {
        fn drop(&mut self) {
            // SAFETY: `self.0` is owned by this value and closed once here.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    // SAFETY: Win32 event handles are thread-safe kernel objects.
    unsafe impl Send for ShutdownEvent {}
    // SAFETY: `SetEvent` and `MsgWaitForMultipleObjects` are safe across threads.
    unsafe impl Sync for ShutdownEvent {}

    pub(super) struct PanicHotkeyHandle {
        shutdown: Arc<ShutdownEvent>,
        worker: Option<thread::JoinHandle<()>>,
    }

    impl PanicHotkeyHandle {
        pub(super) fn register(
            spec: &str,
            on_takeover: Arc<dyn Fn() + Send + Sync>,
        ) -> Option<Self> {
            let Some(parsed) = parse_panic_hotkey(spec) else {
                tracing::warn!(
                    hotkey = %spec,
                    "invalid MCP panic_hotkey configuration; global panic shortcut not registered"
                );
                return None;
            };
            let Some(shutdown) = ShutdownEvent::new().map(Arc::new) else {
                tracing::warn!(
                    hotkey = %spec,
                    "failed to allocate shutdown event for global MCP panic hotkey"
                );
                return None;
            };
            let worker_shutdown = Arc::clone(&shutdown);
            let spec_owned = spec.to_owned();
            let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);
            let worker = match thread::Builder::new()
                .name("rubylight-mcp-hotkey".to_owned())
                .spawn(move || {
                    // SAFETY: message queue creation, RegisterHotKey, PeekMessageW, and
                    // UnregisterHotKey all execute exclusively on this dedicated thread.
                    unsafe {
                        let mut msg = Msg::default();
                        let _ = PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
                        let ok = RegisterHotKey(
                            std::ptr::null_mut(),
                            MCP_PANIC_HOTKEY_ID,
                            parsed.modifiers,
                            parsed.vk,
                        );
                        if ok == 0 {
                            let err = GetLastError();
                            tracing::warn!(
                                hotkey = %spec_owned,
                                win32_error = err,
                                "failed to register global MCP panic hotkey; Pause and Take over UI controls remain active"
                            );
                            let _ = ready_tx.send(false);
                            return;
                        }
                        tracing::info!(
                            hotkey = %spec_owned,
                            "registered global MCP panic hotkey"
                        );
                        let _ = ready_tx.send(true);

                        let handles = [worker_shutdown.0];
                        'pump: loop {
                            let waited = MsgWaitForMultipleObjects(
                                1,
                                handles.as_ptr(),
                                0,
                                INFINITE,
                                QS_ALLINPUT,
                            );
                            if waited == WAIT_OBJECT_0 {
                                break;
                            }
                            if waited != WAIT_OBJECT_0 + 1 {
                                break;
                            }
                            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0
                            {
                                if msg.message == WM_QUIT {
                                    break 'pump;
                                }
                                if msg.message == WM_HOTKEY
                                    && msg.w_param == MCP_PANIC_HOTKEY_ID as usize
                                {
                                    tracing::warn!(
                                        hotkey = %spec_owned,
                                        "global MCP panic hotkey triggered; invoking human takeover"
                                    );
                                    on_takeover();
                                }
                            }
                        }

                        let _ = UnregisterHotKey(std::ptr::null_mut(), MCP_PANIC_HOTKEY_ID);
                    }
                }) {
                Ok(handle) => handle,
                Err(error) => {
                    tracing::warn!(
                        hotkey = %spec,
                        %error,
                        "failed to spawn global MCP panic hotkey thread"
                    );
                    return None;
                }
            };

            match ready_rx.recv_timeout(STARTUP_TIMEOUT) {
                Ok(true) => Some(Self {
                    shutdown,
                    worker: Some(worker),
                }),
                Ok(false) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = worker.join();
                    None
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    tracing::warn!(
                        hotkey = %spec,
                        "global MCP panic hotkey thread did not report startup in time; disabling"
                    );
                    shutdown.set();
                    let _ = thread::Builder::new()
                        .name("rubylight-mcp-hotkey-reaper".to_owned())
                        .spawn(move || {
                            drop(ready_rx);
                            let _ = worker.join();
                        });
                    None
                }
            }
        }
    }

    impl Drop for PanicHotkeyHandle {
        fn drop(&mut self) {
            self.shutdown.set();
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::test_support::Fixture;
    use butterpollo_media_policy::display_policy::Arrangement;
    use rubylight_native_api::mcp_ipc::{
        AgentControlAction, IPC_PROTOCOL_VERSION, McpIpcRequest, McpOp, McpProfile,
    };

    #[test]
    fn spectator_isolated_is_false_without_verified_isolated_lease_and_true_only_when_verified() {
        let f = Fixture::new();
        let backend = StreamMcpBackend::new(Arc::clone(&f.host));

        // 1. No spectator lease at all -> spectator_isolated: false, display_id: None.
        let (_, _, _, geom) = backend.session_status();
        assert!(!geom.spectator_isolated);
        assert_eq!(geom.display_id, None);
        assert!(backend.spectator_lease_info().is_none());

        // 2. Placement verification helper rejects any non-Isolated arrangement or failed topology check.
        assert!(verify_isolated_placement(Arrangement::Isolated, true));
        assert!(!verify_isolated_placement(Arrangement::Isolated, false));
        assert!(!verify_isolated_placement(Arrangement::Extended, true));
        assert!(!verify_isolated_placement(Arrangement::Exclusive, true));
        assert!(!verify_isolated_placement(Arrangement::Primary, true));
        assert!(!verify_isolated_placement(
            Arrangement::PrimaryIsolated,
            true
        ));

        let make_inert = |id: &str| {
            let mut retained = butterpollo_win_display::display::Retained::inert(id);
            retained.mode = (1280, 720, 60_000, false);
            Arc::new(retained)
        };

        // 3. Retained display present WITHOUT an arrangement lease -> spectator_isolated MUST be false!
        *backend.spectator_lease.lock().unwrap() = Some(SpectatorDisplayLease {
            display_id: r"\\.\DISPLAY9".to_owned(),
            retained: make_inert(r"\\.\DISPLAY9"),
            arrangement: None,
            isolated_verified: Arc::new(AtomicBool::new(true)),
            recovery_slot: Arc::new(Mutex::new(None)),
        });
        assert!(!backend.spectator_lease_info().unwrap().isolated);
        assert_eq!(backend.spectator_isolation_verified(), Some(false));
        let (_, _, _, unleased_geom) = backend.session_status();
        assert!(!unleased_geom.spectator_isolated);
        assert_eq!(unleased_geom.display_id, None);

        // 4. Retained display with a non-Isolated arrangement lease -> spectator_isolated MUST be false!
        *backend.spectator_lease.lock().unwrap() = Some(SpectatorDisplayLease {
            display_id: r"\\.\DISPLAY9".to_owned(),
            retained: make_inert(r"\\.\DISPLAY9"),
            arrangement: Some(SpectatorArrangementLease::Test(Arrangement::Extended)),
            isolated_verified: Arc::new(AtomicBool::new(true)),
            recovery_slot: Arc::new(Mutex::new(None)),
        });
        assert!(!backend.spectator_lease_info().unwrap().isolated);
        assert_eq!(backend.spectator_isolation_verified(), Some(false));
        let (_, _, _, extended_geom) = backend.session_status();
        assert!(!extended_geom.spectator_isolated);
        assert_eq!(extended_geom.display_id, None);

        // 5. Retained display with Isolated lease but unverified topology -> spectator_isolated MUST be false!
        *backend.spectator_lease.lock().unwrap() = Some(SpectatorDisplayLease {
            display_id: r"\\.\DISPLAY9".to_owned(),
            retained: make_inert(r"\\.\DISPLAY9"),
            arrangement: Some(SpectatorArrangementLease::Test(Arrangement::Isolated)),
            isolated_verified: Arc::new(AtomicBool::new(false)),
            recovery_slot: Arc::new(Mutex::new(None)),
        });
        assert!(!backend.spectator_lease_info().unwrap().isolated);
        assert_eq!(backend.spectator_isolation_verified(), Some(false));
        let (_, _, _, unverified_geom) = backend.session_status();
        assert!(!unverified_geom.spectator_isolated);
        assert_eq!(unverified_geom.display_id, None);

        // 6. Both Retained display AND verified Arrangement::Isolated lease -> spectator_isolated: true!
        let verified_flag = Arc::new(AtomicBool::new(true));
        *backend.spectator_lease.lock().unwrap() = Some(SpectatorDisplayLease {
            display_id: r"\\.\DISPLAY9".to_owned(),
            retained: make_inert(r"\\.\DISPLAY9"),
            arrangement: Some(SpectatorArrangementLease::Test(Arrangement::Isolated)),
            isolated_verified: Arc::clone(&verified_flag),
            recovery_slot: Arc::new(Mutex::new(None)),
        });
        assert!(backend.spectator_lease_info().unwrap().isolated);
        assert_eq!(backend.spectator_isolation_verified(), Some(true));
        let (_, _, _, verified_geom) = backend.session_status();
        assert!(verified_geom.spectator_isolated);
        assert_eq!(verified_geom.display_id.as_deref(), Some(r"\\.\DISPLAY9"));
        assert_eq!(verified_geom.stream_width, 1280);
        assert_eq!(verified_geom.stream_height, 720);

        // 7. Recovery failure invalidates isolated_verified immediately on both backend & dispatcher;
        //    only a verified recovery restores spectator_isolated to true.
        let backend_arc = Arc::new(backend);
        let dispatcher = HostMcpDispatcher::new(
            AgentGuardConfig {
                enabled: true,
                prefer_spectator_virtual_display: true,
                ..Default::default()
            },
            Arc::clone(&backend_arc) as Arc<dyn HostMcpBackend>,
            false,
        );
        // Populate the dispatcher's cached spectator_lease via SelectSpectatorDisplay
        // (reuses the verified lease on Windows) so we verify the dispatcher does not
        // force spectator_isolated = true from its cache after recovery failure.
        let select_resp = dispatcher.handle_request(
            McpIpcRequest {
                id: 0,
                version: IPC_PROTOCOL_VERSION,
                profile: McpProfile::ComputerUse,
                op: McpOp::AgentControl {
                    action: AgentControlAction::SelectSpectatorDisplay,
                    reason: None,
                    limit: None,
                },
            },
            99,
        );
        #[cfg(windows)]
        {
            assert!(select_resp.ok);
            assert_eq!(
                dispatcher.active_spectator_display_id().as_deref(),
                Some(r"\\.\DISPLAY9")
            );
        }
        #[cfg(not(windows))]
        let _ = select_resp;
        let status_geom = |id| match dispatcher
            .handle_request(
                McpIpcRequest {
                    id,
                    version: IPC_PROTOCOL_VERSION,
                    profile: McpProfile::ComputerUse,
                    op: McpOp::SessionStatus,
                },
                100 + id,
            )
            .result
            .unwrap()
        {
            rubylight_native_api::mcp_ipc::McpResult::SessionStatus(s) => s.geometry,
            other => panic!("unexpected result: {other:?}"),
        };
        assert!(status_geom(1).spectator_isolated);

        // Failed reapply error -> isolated_verified cleared to false.
        assert!(
            run_spectator_recovery_step(&verified_flag, || anyhow::bail!("reapply failed"))
                .is_err()
        );
        assert!(!verified_flag.load(Ordering::Acquire));
        assert!(!backend_arc.spectator_lease_info().unwrap().isolated);
        assert_eq!(backend_arc.spectator_isolation_verified(), Some(false));
        assert!(!backend_arc.session_status().3.spectator_isolated);
        assert!(!status_geom(2).spectator_isolated);

        // Topology check returns false -> stays false.
        assert!(run_spectator_recovery_step(&verified_flag, || Ok(false)).is_err());
        assert!(!verified_flag.load(Ordering::Acquire));
        assert!(!status_geom(3).spectator_isolated);

        // Verified recovery -> cleared before closure runs, restored to true after Ok(true).
        run_spectator_recovery_step(&verified_flag, || {
            assert!(!verified_flag.load(Ordering::Acquire));
            Ok(true)
        })
        .unwrap();
        assert!(verified_flag.load(Ordering::Acquire));
        assert!(backend_arc.spectator_lease_info().unwrap().isolated);
        assert_eq!(backend_arc.spectator_isolation_verified(), Some(true));
        assert!(backend_arc.session_status().3.spectator_isolated);
        assert!(status_geom(4).spectator_isolated);

        // 8. Releasing spectator display drops the lease and clears spectator_isolated cleanly.
        backend_arc.release_spectator_display(r"\\.\DISPLAY9");
        assert!(!verified_flag.load(Ordering::Acquire));
        let (_, _, _, after_release) = backend_arc.session_status();
        assert!(!after_release.spectator_isolated);
        assert_eq!(after_release.display_id, None);
    }

    #[test]
    fn parse_panic_hotkey_handles_default_custom_and_invalid_combos() {
        // Default Ctrl+Alt+Esc (including case/whitespace variations).
        let default_expected = ParsedHotkey {
            modifiers: HOTKEY_MOD_CONTROL | HOTKEY_MOD_ALT | HOTKEY_MOD_NOREPEAT,
            vk: 0x1B,
        };
        assert_eq!(parse_panic_hotkey("Ctrl+Alt+Esc"), Some(default_expected));
        assert_eq!(
            parse_panic_hotkey("  control + ALT + escape "),
            Some(default_expected)
        );

        // Custom combos.
        assert_eq!(
            parse_panic_hotkey("Ctrl+Shift+F12"),
            Some(ParsedHotkey {
                modifiers: HOTKEY_MOD_CONTROL | HOTKEY_MOD_SHIFT | HOTKEY_MOD_NOREPEAT,
                vk: 0x7B,
            })
        );
        assert_eq!(
            parse_panic_hotkey("Win+Alt+Pause"),
            Some(ParsedHotkey {
                modifiers: HOTKEY_MOD_WIN | HOTKEY_MOD_ALT | HOTKEY_MOD_NOREPEAT,
                vk: 0x13,
            })
        );
        assert_eq!(
            parse_panic_hotkey("Alt+X"),
            Some(ParsedHotkey {
                modifiers: HOTKEY_MOD_ALT | HOTKEY_MOD_NOREPEAT,
                vk: u32::from(b'X'),
            })
        );
        assert_eq!(
            parse_panic_hotkey("Shift+Ctrl+9"),
            Some(ParsedHotkey {
                modifiers: HOTKEY_MOD_SHIFT | HOTKEY_MOD_CONTROL | HOTKEY_MOD_NOREPEAT,
                vk: u32::from(b'9'),
            })
        );

        // Invalid combos MUST return None.
        for bad in [
            "",
            "   ",
            "Esc",
            "A",
            "Ctrl+Alt",
            "Ctrl++Esc",
            "Ctrl+Alt+",
            "+Alt+Esc",
            "Ctrl+Ctrl+Esc",
            "Ctrl+Alt+A+B",
            "Ctrl+LCtrl",
            "Ctrl+NotAKey",
            "Ctrl+F25",
        ] {
            assert_eq!(
                parse_panic_hotkey(bad),
                None,
                "invalid panic_hotkey {bad:?} must be rejected"
            );
        }
    }

    #[test]
    fn stream_mcp_bridge_human_takeover_kills_agent_and_defaults_hotkey_unregistered() {
        let f = Fixture::new();
        let cfg = AgentGuardConfig {
            enabled: true,
            require_session_approval: false,
            ..Default::default()
        };
        let bridge = StreamMcpBridge::new(Arc::clone(&f.host), cfg, false);
        assert!(!bridge.panic_hotkey_registered());

        let resp = bridge.dispatcher().handle_request(
            McpIpcRequest {
                id: 1,
                version: IPC_PROTOCOL_VERSION,
                profile: McpProfile::ComputerUse,
                op: McpOp::AgentControl {
                    action: AgentControlAction::RequestControl,
                    reason: None,
                    limit: None,
                },
            },
            100,
        );
        assert!(resp.ok);
        assert_eq!(bridge.hud_snapshot(100).state, AgentState::Active);

        let _ = bridge.human_takeover(110);
        assert_eq!(bridge.hud_snapshot(110).state, AgentState::Killed);

        bridge.reset_kill_local();
        assert_eq!(bridge.hud_snapshot(120).state, AgentState::Idle);
    }
}
