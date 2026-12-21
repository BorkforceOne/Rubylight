---
name: mcp-e2e
description: Stage `rubylight-mcp`, check live MCP bridges, create isolated E2E run manifests, and test Rubylight Host and Nightjar Desktop safely via MCP computer-use and `--dev` tools.
---

# MCP End-to-End Testing (`rubylight-mcp`)

Use this skill when testing Rubylight Host or Nightjar Desktop through the standalone `rubylight-mcp` server (`tools/mcp.py`, `tools/mcp_e2e.py`). See [docs/mcp-computer-use.md](../../../docs/mcp-computer-use.md) for the full wire protocol and security reference.

## Live usability inspection vs isolated E2E

- **Read-only UX/usability dogfooding (configured live bridges):** When MCP servers are already wired for the project, prefer read-only checks (`session_status`, `screen_capture`; plus `dev_logs`/`dev_telemetry` only when `--dev` is explicitly enabled on a read-only diagnostic bridge) to diagnose real UX/readiness issues without modifying host state, restarting services, or injecting faults.
- **Isolated E2E & mutation testing (`RunManifest`):** Any launch, stop, restart, config edit, fault injection, or GPU/stream test (`dev_process`, `dev_config`, `dev_fault_inject`, etc.) MUST use an isolated `RunManifest` (`tools/mcp_e2e.py`) on a temp profile directory and isolated ports in `48518..=48599` (default base `48523`).

## Critical safety rules

1. **Always isolate mutations from the installed host.** Build and test with an isolated `RunManifest` (`tools/mcp_e2e.py`) pointing to a temp profile directory and named isolated ports within `48518..=48599` matching `Ports::from_base` (default base `48523`: `48518..=48544`, never `47984..=47991`, `47998..=48000`, `48002`, or `48010`). Never edit, stop, or restart the installed Rubylight service.
2. **Installed host must be idle** on Windows before GPU/stream tests: run `python3 tools/mcp_e2e.py check-idle` (delegates to `rust/release/e2e_host.installed_idle()`).
3. **Exit code 3 = AMD video-engine hang — STOP, DO NOT RETRY.** `tools/mcp_e2e.py smoke` preserves exit code `3` verbatim and stops immediately without retrying. Inspect logs and check Device Manager for Code 31 before running anything else.
4. **Never leave private `target/` caches.** Build exclusively via `python3 tools/mcp.py build` (delegates to `tools/dev.py cargo`, using the shared `sccache` target pool by default).
5. **Opt in to `--dev` explicitly.** Default `.mcp.json` runs Profile A (`computer-use`, 9 tools) only. Enable Profile B (`dev_*` diagnostics) only with explicit `--dev` opt-in, and require an isolated `RunManifest` for any mutating/process/fault-injection action.

## Workflow

1. **Build and stage `rubylight-mcp`:**
   ```bash
   python3 tools/mcp.py build --release
   ```
   Stages to `~/.cache/rubylight-build/bin/rubylight-mcp` (Linux/macOS) or `%LOCALAPPDATA%\Rubylight\bin\rubylight-mcp.exe` (Windows) and prints its absolute path and SHA-256.

2. **Print client configuration (T3 Code, Claude, Codex, Antigravity):**
   ```bash
   python3 tools/mcp.py print-config
   python3 tools/mcp.py print-config --dev
   ```

3. **Launch Nightjar Desktop and/or Rubylight Host with the opt-in bridge (isolated session):**
   Always set `RUBYLIGHT_RUN_ID=<run_id>` matching the manifest `run_id` (plus `NIGHTJAR_MCP_RUN_ID=<run_id>` for Nightjar Desktop) so `bridge_info.run_id` verifies on `--doctor` and every IPC connect/reconnect:
   - **Nightjar Desktop** (isolates via `NIGHTJAR_CONFIG_DIR` — **never** pass `--config-dir` or `--profile-dir`):
     ```bash
     NIGHTJAR_CONFIG_DIR=<work>/config RUBYLIGHT_RUN_ID=<run_id> NIGHTJAR_MCP_RUN_ID=<run_id> \
         <work>/bin/nightjar --enable-mcp-bridge --mcp-socket <work>/client.sock
     ```
     (Add `--mcp-allow-control` for input leases; `dev_process` sets `NIGHTJAR_CONFIG_DIR`, `RUBYLIGHT_RUN_ID`, and `NIGHTJAR_MCP_RUN_ID` automatically when launching from a manifest.)
   - **Rubylight Host** (isolates via `--config-dir`, `--port <base_port>`, and `RUBYLIGHT_RUN_ID`):
     ```bash
     RUBYLIGHT_RUN_ID=<run_id> \
         <work>/bin/butterpollo --config-dir <work>/config --port 48523 --enable-mcp-bridge --mcp-socket <work>/host.sock
     ```
     (Add `--mcp-allow-control`, `--mcp-allow-dev` only for isolated diagnostics; `--mcp-pipe <path>` is accepted on Windows.)

4. **Create and validate an isolated `RunManifest`:**
   ```bash
   python3 tools/mcp_e2e.py check-idle
   python3 tools/mcp_e2e.py manifest create --out <work>/run-manifest.json \
       --run-id <run_id> \
       --profile-dir <work>/config \
       --host-pid <host-pid> --host-exe <work>/bin/butterpollo \
       --host-pipe <work>/host.sock \
       --client-pid <client-pid> --client-exe <work>/bin/nightjar \
       --client-pipe <work>/client.sock \
       --port http=48523
   python3 tools/mcp_e2e.py manifest validate <work>/run-manifest.json
   ```
   `manifest create` automatically probes `host_started_unix_ms` and `client_started_unix_ms` for live PIDs (required by `dev_process` before any destructive `stop` / `restart` / `force_kill`).

5. **Run doctor / live smoke / post-teardown smoke:**
   ```bash
   python3 tools/mcp.py doctor --manifest <work>/run-manifest.json --json
   python3 tools/mcp_e2e.py smoke --manifest <work>/run-manifest.json --json
   # After stopping isolated candidates:
   python3 tools/mcp_e2e.py smoke --manifest <work>/run-manifest.json --expect-stopped --json
   ```
   When `--manifest` is supplied, `rubylight-mcp` validates `isolated: true`, non-empty `run_id`, non-installed `profile_dir`, and `ports` in `48518..=48599`, refuses any `--socket` override outside the manifest, probes ONLY the manifest's target-filtered endpoints (never falling back to default bridges), and verifies `bridge_info` endpoint + exact `run_id` on both `--doctor` and every ordinary IPC connect/reconnect. `smoke` (live) succeeds (exit `0`) when doctor exits `0` with `reachable_count >= 1`; `smoke --expect-stopped` (post-teardown) succeeds (exit `0`) when all owned PIDs have exited and doctor exits `2` with `reachable_count == 0`.

6. **Run MCP server over stdio:**
   ```bash
   python3 tools/mcp.py run --target auto
   python3 tools/mcp.py run --target desktop --dev --manifest <work>/run-manifest.json
   ```
   `--target desktop` is normalized to `nightjar` for `rubylight-mcp`.

## Tool surface (current `rust/mcp/src/tools.rs`)

- **Profile A (`computer-use`, default, 9 tools):**
  `session_status`, `screen_capture`, `wait_for_visual_change`, `mouse_action`, `keyboard_type`, `keyboard_hotkey`, `clipboard_get`, `clipboard_set`, `agent_control`
  (human-only actions `approve_session`, `deny_session`, and `reset_kill_switch` are never exposed).
- **Profile B (`diagnostics`, `--dev` only, 8 tools):**
  `dev_process`, `dev_telemetry`, `dev_logs`, `dev_config`, `dev_fault_inject`, `dev_watchdogs`, `dev_wait_for_state`, `dev_assert_frame`.
  Destructive `dev_process` actions (`stop`, `restart`, `force_kill`) verify PID ownership strictly against full canonical executable paths and a required non-zero OS process creation timestamp (`host_started_unix_ms` / `client_started_unix_ms`, fail closed); `launch` and `restart` refuse bare executables, propagate `RUBYLIGHT_RUN_ID` (and `NIGHTJAR_MCP_RUN_ID` + `NIGHTJAR_CONFIG_DIR` for Nightjar), enforce consistent `Ports::from_base` manifest offsets, and require validated isolated `launch_args` (`--config-dir` + `--port <base_port>` + `--mcp-pipe`/`--mcp-socket` for `butterpollo`; `--enable-mcp-bridge` + `--mcp-socket` without `--config-dir`/`--profile-dir` for `nightjar`).

## Windows worker workflow

- Run GUI launch, window capture, and input-bridge checks in **interactive desktop session 1**, never SSH session 0.
- Use `stdio` over SSH (`python tools/mcp.py run ...`) or loopback-only `--http 127.0.0.1:<port>` with its CSPRNG Bearer token; never bind `0.0.0.0` or LAN addresses.
- Keep `TEMP`/`TMP` short (e.g. `D:\t`), never touch the installed Rubylight service or `C:\ProgramData\Butterpollo\config`, and stop immediately on exit code `3`.
- Verify teardown with `python tools/mcp_e2e.py smoke --manifest <work>/run-manifest.json --expect-stopped` and remove temp run directories when finished.
