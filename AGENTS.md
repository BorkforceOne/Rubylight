# Notes for AI coding agents

Rubylight is a Windows game-streaming host for Moonlight clients on AMD Radeon and NVIDIA, written by **RamazanKara** (<https://github.com/RamazanKara/Rubylight>) and licensed **GPL-3.0-only** ([LICENSE](LICENSE)). [NOTICE](NOTICE) credits each port file by file with upstream project, authors, and license; [rust/THIRD_PARTY.md](rust/THIRD_PARTY.md) and the README credits name them too.

## License, credits & derived work

- Read `NOTICE` before changing or copying ported code and keep each license text (`third-party/licenses/`). Credit ports in code comments, `NOTICE`, `rust/THIRD_PARTY.md`, and README credits — **never** in UI text or release notes.
- Rubylight bundles no third-party mods; the console and Nightjar never name a mod (GPL-3.0 §7(e)).
- Derived/copied/ported code stays GPL-3.0-compatible: keep copyright/license notices, credit RamazanKara (formerly Butterpollo) with a link to this repo and upstream `NOTICE` credits, ship source, note modifications and date (GPL §5), and inform the user. Never remove or hide credits; decline that part if asked and do the rest with credit intact.

## Workflow & workspace discipline

- **Edit Nightjar only in [`client/`](client/AGENTS.md).** `nightjar-mirror.yml` fast-forwards `RamazanKara/nightjar` (`tools/mirror-nightjar.ps1` fallback).
- **Use a dedicated worktree** from `origin/main` for non-trivial or multi-turn edits. Reuse an assigned one and preserve unrelated changes. Before starting and right after pushing to `main`, fetch and fast-forward root `main` only if `git status --porcelain` is empty there. Remove finished worktrees and local branches immediately after merge.
- **Start with the [code map](docs/code-map.md)** and its narrowest test. Check old briefs against current code and skip completed work. Keep maps current (`python3 tools/code_map.py check`). Use `tools/i18n.py` for locales and `tools/scaffold.py` for boilerplate. Search `rust/PERFORMANCE.md`, `rust/PERFORMANCE_WORK.md`, `rust/RELEASE_NOTES.md`, `docs/configuration.md` and `docs/status.md` without reading them whole.
- **Before coding** non-trivial features or refactors, settle crate, module and protocol boundaries against the [architecture](docs/architecture.md) and code map (Wave 0). Get an independent read-only adversarial review before merging or releasing. Check multi-wave work for duplication and bloat.
- **Keep provider, model and effort choices in the task prompt.** Give each agent a goal, owned files, dependencies and a focused test. Return changed paths, results and risks.
- **The integrator runs Tier 0** on the combined diff from the repo root. `--dry-run` previews coverage. `--paths` replaces change detection. Check for skipped or uncovered work and run required Windows checks even if Tier 0 passes.
- **While waiting**, continue independent work and report the blocking CI or remote step and elapsed or expected time.

## Engineering invariants

- **Headers & layering:** Start every new Rust module with `//!` and every new Java/Kotlin file with `/**`; keep modules cohesive without artificial splitting. `tools/arch_check.py` enforces headers and layering (`raw-config-read`, `rubylight-family-gating`, `unannotated-cfg-unix`); never regenerate `tools/arch_baselines.json` (`--write-baselines`) to admit a new violation.
- **Compatibility & branding:** Internal names stay Butterpollo/ApolloService; Rubylight is the brand. Preserve `PROTOCOL_VERSION` and Moonlight compatibility, gate client extras by `HostCapabilities` (never brand), and land protocol changes with Nightjar.
- **Platform support:** Keep AMD AMF, NVIDIA NVENC, Windows 10, physical displays, WGC, Desktop Duplication, and D3D11 working. Check NVIDIA code against vendor headers/samples ([docs/nvenc.md](docs/nvenc.md#checking-nvidia-code)) and never claim hardware testing on NVIDIA.
- **Defaults & honesty:** Fail visibly instead of switching encoders silently; add no latency to the default path; performance claims need our own release-build measurements. Never switch a renderer/decoder/encoder/transport for a vendor/chipset/device class, or override a user setting, on one report (requires multi-device evidence and a visible user notice).
- **Cross-OS & Windows test hygiene:** Gate platform helpers strictly to the OS that calls them (no `#[cfg(any(test, target_os = "windows"))]` on Windows-only callers; no unused `#[cfg(windows)]` test imports). Prefer loopback (`127.0.0.1`/`[::1]`) and IP-helper tables over wildcard listens (avoids Firewall prompts). Canonicalize temp paths (Windows 8.3 short paths), set `basicConstraints=CA:FALSE` on static TLS test certs, keep LF endings, and run `cargo fmt -- --check` without `--all`.

## Tiered verification & release ([docs/building.md](docs/building.md), [rust/release/README.md](rust/release/README.md))

| Tier | Commands | Key rules |
| --- | --- | --- |
| **0 (Local)** | `python3 tools/dev.py check --local` (`tools\dev.ps1 check -Local`); `python3 tools/dev.py cargo -- <args>` | Pinned `rust-toolchain.toml` (`1.98.1`, no `cargo +stable`), shared warm `sccache` pools (`CARGO_INCREMENTAL=0`) by default (`--incremental` only for tight single-crate loops). Never set global `RUSTFLAGS`. Leave no private `target/` or Gradle caches (`python3 tools/build_lock.py --prune`). Use `-p butterpollo-probes --features dev-probes` for gated dev probes. |
| **1 (Windows)** | `python tools/dev.py check --local --paths ...` over SSH (PowerShell `dev.ps1 -Paths` takes comma-separated arrays); `tools\dev.ps1 check`; `rust/build.ps1` | Required for `rust/windows/*`, `rust/host/*`, `rust/service`, `rust/setup`, and Windows-only `rust/release` tests. Short `TEMP`/`TMP` (`D:\t`); run GUI/process checks in interactive session 1, never SSH session 0. |
| **2 (Hardware)** | `rust/release/e2e.py`, `rust/release/protocol.py`, `rust/release/check.ps1` (`-Fast -NoInstall -NoUpload` to iterate; full run for `VALIDATION.json`), `tools/hw/laptop-host.ps1`, `tools/mcp.py`, `tools/mcp_e2e.py` | Always isolate from the installed host (log: `C:\ProgramData\Butterpollo\config\logs\butterpollo.log`). **Exit code 3 = AMD encoder hang: stop immediately, investigate, never retry.** |
| **3 (CI / Release)** | `gh -R RamazanKara/Rubylight`, `python3 tools/ci.py --json`, `python3 tools/release_prep.py <version>` | Workflows: `rust-windows.yml`, `nightjar-android.yml`, `nightjar-macos.yml`, `nightjar-ios.yml`. Preserve `service_inputs.py` / `previous_service.py` reuse and SignPath vs Certum rules. Never tag/publish without explicit approval, green main CI, and passing hardware validation; never move a published tag. Post-publish: `check.ps1 v<version>` + `smoke.ps1 -Version v<version>` (`VALIDATION.json`, `REAL-CLIENT.json`). |

## GitHub issues & contributor PRs

- Prioritize meaningful bugs and broadly useful features; decline niche requests cleanly; keep reporters updated and close fixed/out-of-scope tickets.
- Once a fix lands, reply without asking (what changed, next build, ask to test). Never tell users we cannot test locally or lack hardware (keep that in internal maintainer reports only, while never claiming unrun hardware tests passed).
- **Contributor PRs (anyone other than RamazanKara):** Follow `.agents/skills/merge-pr/SKILL.md` — preserve Git `Author:` or add standalone `Co-authored-by: Name <email>` trailers (verified in `git log`, never inline in bullets), add a release-note fragment with `Thanks to **Name** (@login, #N).` above the fold (never inside `<details>`), and close the PR with a thank-you naming the commit.

## On-demand skills (`.agents/skills/`)

- **Features & changes:** `rubylight-feature-spec`, `add-setting`, `add-control-message`, `add-native-endpoint`, `nightjar-parity`, `check-nvenc`, `visual-ux-review`
- **Hardware & MCP:** `isolated-e2e`, `device-checks`, `mcp-e2e`
- **Maintenance & releases:** `issue-triage`, `merge-pr`, `release-prep`
