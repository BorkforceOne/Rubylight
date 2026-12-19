# Rubylight MCP Server (`rubylight-mcp`)

`rubylight-mcp` is a standalone dual-mode Model Context Protocol (MCP) server for **Nightjar Desktop** and **Rubylight Host**. It lives in its own workspace crate (`rust/mcp`) so neither `butterpollo` nor `nightjar-desktop` depends on `rmcp`.

All communication with the running streaming host or desktop client uses the shared, `serde`-only localhost IPC wire protocol in `client/protocol/native-api/src/mcp_ipc.rs` (`MAX_IPC_REQUEST_BYTES = 64 KiB`, `MAX_IPC_RESPONSE_BYTES = 16 MiB`, 5 s capture timeout, 2 s control timeout).

## Quick Start

### stdio (default)

```bash
rubylight-mcp --target auto
```

Enable Profile B diagnostics explicitly with `--dev`:

```bash
rubylight-mcp --target auto --dev
```

CLI flags:

| Flag | Description |
| --- | --- |
| `--dev` | Register the 6 `dev_*` diagnostic tools in addition to the 9 computer-use tools (default: off). |
| `--target auto\|nightjar\|host` | Localhost bridge to connect to (`auto` tries Nightjar first, then Host). |
| `--socket <path>` | Override the default Unix socket or Windows named-pipe path. |
| `--http <127.0.0.1:port>` | Serve Streamable HTTP at `/mcp` on a loopback address only. |
| `--token <tok>` | Explicit Bearer token for `--http` (mutually exclusive with `--token-file`). |
| `--token-file <path>` | Read Bearer token from file for `--http`. |

Default socket paths:

- **Nightjar Desktop**: `$XDG_RUNTIME_DIR/nightjar-mcp/mcp.sock` (Linux), `<temp_dir>/nightjar-mcp-<uid>/mcp.sock` (macOS), `\\.\pipe\nightjar-mcp-<SID>` (Windows; pass `--socket` or set target)
- **Rubylight Host**: `$XDG_RUNTIME_DIR/rubylight/mcp.sock` (Linux), `<temp_dir>/rubylight-mcp-<uid>/mcp.sock` (macOS), `\\.\pipe\Rubylight.Mcp.<id>` (Windows)

## Workspace Harness Config (`.mcp.json`)

The repository ships a default `.mcp.json` launching `rubylight-mcp --target auto` (9 computer-use tools only) plus a disabled `rubylight-dev` entry that developers can opt into locally.

## Tool Profiles

### Profile A — `computer-use` (default, 9 tools)

1. `session_status` — active mode, virtual display dimensions/DPI scale, agent state, human-override cooldown, held keys/buttons.
2. `screen_capture` — `{ max_width?, format?: "webp"|"jpeg"|"png", crop?: { x, y, width, height } }` → MCP `ImageContent` + geometry/DPI/hash metadata.
3. `wait_for_visual_change` — `{ since_hash?, timeout_ms?, min_diff_pct?, region?, format?, max_width? }` → polls frames (75 ms interval, capped at 30 s) and returns real pixel delta % + updated `ImageContent`.
4. `mouse_action` — `move`, `click`, `double_click`, `right_click`, `down`, `up`, `drag`, `scroll`. Logical coordinates are validated against `DisplayGeometry::logical_to_stream` before forwarding.
   - Note: `MouseActionReq` carries validated **logical** coordinates (`f64`) so bridges applying `DisplayGeometry::logical_to_stream` do not double-scale on HiDPI displays. The tool response also includes the computed physical stream coordinates (`stream`, `stream_to`).
5. `keyboard_type` — Unicode text input over the reliable channel.
6. `keyboard_hotkey` — key chords (e.g. `["Ctrl", "C"]`) with guaranteed modifier-release tracking.
7. `clipboard_get` — read clipboard text (value redacted in audit logs).
8. `clipboard_set` — write clipboard text (value redacted in audit logs).
9. `agent_control` — `request_control`, `release_control`, `select_spectator_display`, `pause_for_human`, `status`, `audit_tail`. Human-only actions (`approve_session`, `deny_session`, `reset_kill_switch`) are never exposed as MCP tools.

### Profile B — `diagnostics` (`--dev` only, 6 additional tools)

Registered only when `--dev` is passed:

1. `dev_process` — `status`, `launch`, `stop`, `restart`, `force_kill` for allowlisted `butterpollo` / `nightjar` processes only (no arbitrary shell execution).
2. `dev_telemetry` — lock-free `TelemetrySnapshot`.
3. `dev_logs` — filtered tracing log tail (`level`, `target_prefix`, `limit`).
4. `dev_config` — `get`, `diff`, `patch`, `switch_profile` (`gaming` | `workstation`), `verify_migration`.
5. `dev_fault_inject` — `idr_request`, `packet_loss_pct`, `jitter_ms`, `bandwidth_cap_kbps`, `disconnect_reconnect`, `clear_all`.
6. `dev_watchdogs` — virtual-display, audio-route, and stuck-key watchdog health report.

## Safety Guardrails

Enforced in the bridge via `rubylight_native_api::mcp_ipc::AgentGuard`:

- **Disabled by default**: agent control starts in `Disabled` and rejects lease requests and input until explicitly enabled in the host/client UI.
- **Explicit session approval**: requesting control transitions to `AwaitingApproval`; input actions fail until the human approves.
- **Immediate human preemption**: local human input immediately transitions `Active` → `HumanPaused`, releases all held keys/buttons, and enforces a takeover cooldown (default 5 s). After cooldown expiry, state returns to `Idle` and requires a fresh `request_control`.
- **Global panic kill switch**: default `Ctrl+Alt+Esc` immediately enters `Killed`, releases all held keys/buttons, and cannot be cleared by the agent.
- **Rate limiting**: sliding 1-second window (default 10 actions/s, clamped to `1..=60`).
- **Stuck-key watchdog & disconnect cleanup**: held keys/buttons are released after inactivity timeout or immediately on IPC disconnect.
- **Redacted audit log**: bounded 64-entry ring buffer; clipboard contents are stored only as `<redacted N bytes>`.

## Loopback Streamable HTTP Security (`--http`)

When `--http <addr:port>` is enabled:

- Rejects any non-loopback IP address (`0.0.0.0`, `[::]`, LAN IPs) at startup.
- Generates a 32-byte (256-bit) CSPRNG hex Bearer token printed once to `stderr` if neither `--token` nor `--token-file` is provided.
- Validates `Authorization: Bearer <token>` in constant time (`subtle::ConstantTimeEq`), returning `401 Unauthorized` otherwise.
- Validates `Host` against exact loopback authorities (`127.0.0.1:<port>`, `[::1]:<port>`, `localhost:<port>`), returning `403 Forbidden` to prevent DNS rebinding.
- Rejects any non-loopback `Origin` header (and `Origin: null`) with `403 Forbidden`.
- Enforces a `2 MiB` maximum request body size (`413 Payload Too Large`).
