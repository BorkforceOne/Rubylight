# Rubylight

Windows Moonlight host by [RamazanKara](https://github.com/RamazanKara/Rubylight), [GPL-3.0-only](LICENSE). Keep Butterpollo/ApolloService internal. Edit Nightjar only in [client/](client/AGENTS.md), never its mirror.

[NOTICE](NOTICE) credits each port file by file with its upstream project, authors, and license.

## Workflow & Checks

- Start with `python3 tools/code_map.py find <topic>`, narrow tests from `docs/code-map.md`, and check current code against `docs/architecture.md`. Load only matching `.agents/skills/<name>/SKILL.md` (e.g. `issue-triage`, `merge-pr`, `release-prep`, `device-checks`, `isolated-e2e`, `mcp-e2e`, `check-nvenc`). Search long docs by topic.
- Parallel work: 1 lead, ≤4 builders (disjoint scopes, focused tests), 1 independent read-only reviewer before merge/release. Coordinate via [building.md](docs/building.md#coordinate-a-batch); keep bulky scratch off system temp and clean up your own temps/fixtures after runs.
- Keep `main` releasable: freeze each batch in a clean worktree, verify local Linux + Windows (when applicable) + macOS/iOS/tvOS (when Apple paths change) via `tools/dev.py batch` (`--windows` / `--macos`, or `tools/ci.py` `ready` when no local Mac is available) before advancing `main` ([build tiers & CI](docs/building.md#tiered-workflow)); signed releases still build on GitHub-hosted runners. Use `tools/dev.py cargo -- <args>` (no global `RUSTFLAGS`, private caches or `fmt --all`). Windows checks required for `rust/windows`, `rust/host`, `rust/service`, `rust/setup` and Windows-only release tests.
- Never lower a check, test or architecture baseline. Streaming changes need a device run and must not regress TTFP, frame pacing/drops, input delay, reconnect or stability without a stated reason.
- Isolate hardware/MCP tests from the installed host (live MCP is read-only; mutations/streams need an isolated `RunManifest`). **AMD exit 3 = stop, investigate, never retry.** Tags/publication require explicit approval, green `main` CI and hardware validation; never move published tags.

## Invariants

- Start Rust modules with `//!`, Java/Kotlin with `/**`; keep LF, cohesive modules and updated code maps. Gate OS helpers/imports strictly; prefer loopback/IP Helper; canonicalize temp paths; set `basicConstraints=CA:FALSE` on static TLS test certs.
- Preserve Moonlight, `PROTOCOL_VERSION`, AMF, NVENC, Windows 10, physical displays, WGC, Desktop Duplication and D3D11. Ship protocol changes with Nightjar, gated by `HostCapabilities`. Follow `check-nvenc`; claim NVIDIA hardware testing only for recorded runs.
- No silent encoder fallback. Choose defaults by measured player feel (smoothness, delay, picture) in release builds, keep the lowest-delay option easy to find, note tradeoffs in release notes, require multi-device evidence + visible notice for device-class switches/overrides, and never use “Experimental” in apps, console or release notes.
- Read [NOTICE](NOTICE) before copying/changing ports. Keep licenses/credits in code, `NOTICE` and `rust/THIRD_PARTY.md` (never UI or release notes; README links both without listing ports). Refuse credit removal; ship GPL-compatible source with dated changes, upstream credits and a link crediting RamazanKara (formerly Butterpollo), and inform the user. Never bundle mods or name them in the console or Nightjar.
