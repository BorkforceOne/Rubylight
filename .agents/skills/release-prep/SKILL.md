---
name: release-prep
description: Prepare and verify a Rubylight host or Nightjar client release (fragments, version bump, full review, checks, pre-release hardware validation, signing rules, tagging, and signed-release attestation).
---

# Release Preparation (Host & Nightjar)

Use this skill when preparing a release, assembling release notes, checking service/signing invariants, running pre-release hardware validation, or attaching signed-release attestations. **Never tag or publish without explicit maintainer approval, never burn a public tag before hardware validation passes, and never move a published tag.** Always edit Nightjar inside `Rubylight/client/` (the sole editing source of truth; never edit the mirrored `RamazanKara/nightjar` repository directly).

## Tiered release workflow

- **Tier 0 (Linux / local fast loop):** Run `python3 tools/dev.py check --local` (pinned `1.98.1` from `rust-toolchain.toml`, no `cargo +stable` overrides, NVMe-backed user cache pool) and orchestrate release prep idempotently with `python3 tools/release_prep.py <version>`.
- **Tier 1 (Remote Windows build worker):** Run Windows host/driver/service checks and `pwsh rust/build.ps1` with short `TEMP`/`TMP` (`$env:TEMP="D:\t"; $env:TMP="D:\t"`) in an interactive desktop session (not SSH session 0) and loopback/IP-helper firewall hygiene.
- **Tier 2 (Radeon / hardware workstation):** Run pre-release isolated e2e, `rust/release/check.ps1 <rc-tag> -NoInstall -NoUpload`, `tools/hw/laptop-host.ps1`, and attached device checks. **Exit code 3 = AMD encoder hang — stop immediately, never retry.**
- **Tier 3 (CI & release):** Check green main CI on the exact SHA via `python3 tools/ci.py --json`, run Nightjar's single trusted `dry_run=true` build -> Windows Defender scan -> verified exact-SHA promotion on stable tag push, push approved tags by commit SHA, and run post-publish `check.ps1` + `smoke.ps1` with strict remote asset verification (`VALIDATION.json` + `REAL-CLIENT.json`).

## Unified idempotent release orchestrator (`tools/release_prep.py`)

Run from the repository root (re-running with the same `--manifest` after a partial failure or after `bump.py` consumed `notes.d` is 100% idempotent):

```sh
python3 tools/release_prep.py <version> [--nightjar-code <int>] [--manifest <path>] [--skip-gates] [--json] [--dry-run]
# Read-only audit of current/candidate release without mutating files:
python3 tools/release_prep.py [<version>] --audit-only [--manifest <path>] [--json]
```

What `tools/release_prep.py` coordinates:
1. Checks `rust/release/service_inputs.py` invariant (flags clearly if service inputs changed without bumping `rust/service/Cargo.toml`).
2. Runs `rust/release/bump.py <version>` (skips if `Cargo.toml` is already at `<version>` and manifest confirms the bump) AND atomically bumps `client/app/build.gradle` (`versionName` + auto-incremented `versionCode` unless `--nightjar-code` is given, never double-incrementing on re-run).
3. Collects `rust/release/notes.d` and `client/notes.d` (via `tools/nightjar_notes.py`) into structured 3-tier changelog drafts + `<=500`-char Play Store changelog, and audits:
   - Every non-RamazanKara merged PR since the previous tag has `Thanks to **Name** (@login, #N).` **above the fold** (never inside `<details>`).
   - Zero port credits leaked into release notes.
4. Writes a machine-readable `prev-tag..HEAD` review packet (`review-packet.json` beside the manifest: commits, touched areas, risk flags, merged PRs, and referenced GitHub issues to comment on post-release).
5. Runs local static/verification gates (`i18n.py check`, `arch_check.py`, `code_map.py check`, `generated_docs.py --check`, `generate-settings.py --check`, `gen_design_tokens.py --check`, `git diff --check`).

## Release-note & credit rules (`AGENTS.md`, `rust/release/notes.d/README.md`, `client/notes.d/README.md`)

- Put pending notes in topic fragments (`rust/release/notes.d/<topic>.md` for host; `client/notes.d/<topic>.md` for Nightjar) rather than editing `rust/RELEASE_NOTES.md` on feature branches.
- **High-signal changelog structure (mandatory at release assembly):** When folding fragments into `rust/RELEASE_NOTES.md` (`## New in <version>`) and Nightjar GitHub release notes, reorganize flat fragments into three tiers so fast releases stay effortless to skim:
  1. **1–2 sentence summary** of what matters most to someone upgrading.
  2. **What's new** (≤5–6 notable user-facing changes, grouping related commits/fragments; omit on fix-only patches) and **Fixes** (concise user-symptom-first one-liners, grouped by platform/area if >4). Use `####` subheadings in `rust/RELEASE_NOTES.md` (since `body.md` wraps notes under `### New in <version>`) and `##` in Nightjar's standalone release body.
  3. **`<details><summary>Under the hood</summary>`** (collapsed by default) for protocol opcodes, driver/shader/RLS internals, congestion/buffer tuning, and migration/perf details. Omit pure internal refactors and test/CI changes.
- **Contributor PR credits:** Every merged PR by anyone other than RamazanKara MUST get a fragment ending with `Thanks to **Name** (@login, #N).` — always keep contributor credits visible above the fold (never inside `<details>`).
- **Port credits stay OUT of release notes and UI** (they belong in code comments, `NOTICE`, `rust/THIRD_PARTY.md`, and README credits).
- State user-facing impact with our own release-build measurements only; never add an "Experimental" label.

## Pre-release whole-range review (mandatory before tagging)

1. Review the full diff from the previous release tag to the candidate SHA (`git log <prev-tag>..<sha>` plus the `review-packet.json` generated by `tools/release_prep.py`), together with the assembled 3-tier release notes (host and Nightjar if shipping together). Fix every finding before tagging.
2. Verify main CI is green on the exact candidate SHA:
   ```sh
   python3 tools/ci.py --json
   gh -R RamazanKara/Rubylight run list --branch main --limit 10
   ```
   Workflows: `rust-windows.yml` (host, including parallel `web-lint`), `nightjar-android.yml`, `nightjar-macos.yml`, and `nightjar-ios.yml` (Nightjar).

## Host release steps

1. **Service version & reuse rule (`service_inputs.py` / `previous_service.py`):** If anything in `rust/service/`, `rust/core/src/{update_recovery,update_files}.rs`, `rust/core/src/state/file.rs`, `rust/assets/version_info.rs`, or `rust/assets/butterpollo.ico` changed, bump `rust/service/Cargo.toml` and run:
   ```sh
   python3 rust/release/service_inputs.py --update
   ```
   (`rust/release/test_release.py` and `tools/release_prep.py` fail if `rust/service/inputs.txt` is stale. While the service version is unchanged, `previous_service.py` reuses the previous release's verified `butterpollo-service.exe` so its hash reputation carries over; CI requires this.)
2. **Bump version, fold fragments & run static gates:**
   Run `python3 tools/release_prep.py <version>` (or `python3 rust/release/bump.py <version>` directly for host-only), polish `## New in <version>` in `rust/RELEASE_NOTES.md` into the 3-tier structure, then re-run `python3 tools/release_prep.py <version> --audit-only` to verify contributor credits above the fold and zero port-credit leaks.
3. **Full Windows verification gates (Tier 1 Windows worker, interactive desktop session):**
   ```powershell
   $env:TEMP="D:\t"; $env:TMP="D:\t"
   python tools/i18n.py check
   python tools/arch_check.py
   python tools/code_map.py check
   python tools/generated_docs.py --check
   python client/scripts/generate-settings.py --check
   python client/scripts/gen_design_tokens.py --check
   python tools/dev.py test-suite tools
   python tools/dev.py test-suite rust/release
   git diff --check
   pwsh rust/build.ps1
   ```
   Also verify `cargo fmt -- --check` (without `--all`).
4. **Signing rules (SignPath vs Certum):**
   - **SignPath (`SIGNPATH_PROJECT` configured):** requires fresh builds without Rust cache reuse, waits for exact job names `test` and `lint`, and never reuses `main`'s unsigned build.
   - **Certum (`CERTUM_SIGNING=true`):** signs in the isolated `certum` job (`release-signing` environment) via `certum-login.ps1` + `sign-local.ps1`; `publish` fails closed unless `certum` succeeded. Without `CERTUM_SIGNING`, `LOCAL_SIGNING=true` leaves the release as a draft for manual `sign-local.ps1`.
   - The NVIDIA component (`rubylight-nvidia-component-<version>.zip`) is never signed and never blocks `publish`.
5. **Pre-release hardware validation (Tier 2 — MANDATORY before tagging):**
   Validate the exact green `main` release candidate on real hardware **before** pushing `v<version>` (exit code 3 = AMD encoder hang — stop immediately and investigate, never retry; fix any failure on `main` and re-validate before tagging):
   ```powershell
   # Radeon workstation: full stream matrix (H.264/HEVC/VRR/AV1/1440p120/PyroWave) + e2e.py + protocol.py on an isolated host
   pwsh rust/release/check.ps1 <green-main-rc-tag> -NoInstall -NoUpload
   ```
   *(If no RC tag exists yet, run `rust/release/e2e.py`, `rust/release/protocol.py`, and `rust/release/soak.ps1 -Mode short` directly against the local `rust/build.ps1` package.)*
   Also run remote-host & attached device checks against the candidate build per `.agents/skills/device-checks/SKILL.md` (e.g., `pwsh tools/hw/laptop-host.ps1 -Out <dir> -Package <pkg>`, `tools/hw/run.ps1 -Batch <device>` for handheld, TV, phone, and desktop devices).
6. **Tagging (ONLY after maintainer OK, green main CI, AND passing pre-release hardware validation):**
   Push the tag by commit SHA (avoids colliding with Nightjar subtree `v4.x` tags in local clones):
   ```sh
   git push origin <green-main-sha>:refs/tags/v<version>
   ```
7. **Signed-release upgrade check & attestation upload (after `v<version>` publishes):**
   Verify the final signed installer upgrades cleanly over the installed host and upload + verify `VALIDATION.json` and `REAL-CLIENT.json` on the published GitHub release:
   ```powershell
   pwsh rust/release/check.ps1 v<version>            # Radeon workstation signed upgrade + VALIDATION.json (exit 3 = AMD hang, do not retry)
   pwsh rust/release/smoke.ps1 -Version v<version>   # Measurement client real-client check + REAL-CLIENT.json (exits non-zero unless verified on remote release; pass -NoUpload to skip)
   ```

## Nightjar release steps

1. Run `python3 tools/release_prep.py <version>` (which bumps `versionName` and `versionCode` in `client/app/build.gradle` atomically and runs `tools/nightjar_notes.py` to enforce Google Play's 500-char limit and build the 3-tier draft).
2. **Signing (`client/AGENTS.md`):** Never change `applicationId` (`com.butterpollo.client`) or the signing key. Copy `keystore.properties` from outside the repo into `client/` only for the build, delete it immediately after, and never print or commit it. Verify `apksigner verify --print-certs` SHA-256 equals `312ed322c7c29d1aec4fae4a3979ebcb557af44d821d7f4746c0968548eb630b`.
3. **Mirroring, single trusted `dry_run` & verified promotion:** CI mirrors `Rubylight/client/` to `RamazanKara/nightjar` via `nightjar-mirror.yml` once Nightjar checks pass (manual fallback: `tools\mirror-nightjar.ps1`). Before pushing `v<version>` on `RamazanKara/nightjar`:
   - Run `release.yml` with `dry_run=true` on the exact release commit on `main` (produces signed artifacts with 5-day Android retention + `provenance.json` SHA-256 manifest).
   - Scan the signed Windows artifact with Windows Defender and run pre-release device checks on available hardware (Android handheld/TV/phone, Desktop) against an isolated candidate host per `.agents/skills/device-checks/SKILL.md`.
   - On approved stable tag push (`v<version>`, never RC tags), `release.yml` verifies `provenance.json` + exact SHA-256 digests and promotes the validated `dry_run` artifacts directly into the release without rebuilding (failing closed to a full trusted rebuild if any artifact is missing, expired, or mismatched) while preserving downstream `pages-repos` and `play` jobs. Never skip `dry_run=true` and never promote RC builds to stable.
