---
name: release-prep
description: Prepare and verify a Rubylight host or Nightjar client release (fragments, version bump, full review, checks, pre-release hardware validation, signing rules, tagging, Play Store upload, and signed-release attestation).
---

# Release Preparation (Host & Nightjar)

Use this skill when preparing a release, assembling release notes, checking service/signing invariants, running pre-release hardware validation, publishing to GitHub/Google Play, or attaching signed-release attestations. Global Tier 0–3 defaults and worktree discipline live in `AGENTS.md` and `client/AGENTS.md`.

**Hard stops:**
- Never tag or publish without explicit maintainer approval, green main CI, and passing hardware validation.
- Never burn a public tag before hardware validation passes, never move a published tag, and never promote RC tags to stable.
- Confirm target semver (`patch` vs `minor`) before bumping if the maintainer did not state the exact version.
- Always edit Nightjar inside `client/` (sole editing source of truth; never edit `RamazanKara/nightjar` directly).

## Unified idempotent release orchestrator (`tools/release_prep.py`)

Run from the repository root (re-running with the same `--manifest` after a partial failure or after `bump.py` consumed `notes.d` is 100% idempotent):

```sh
python3 tools/release_prep.py <version> [--nightjar-code <int>] [--manifest <path>] [--skip-gates] [--json] [--dry-run]
python3 tools/release_prep.py [<version>] --audit-only [--manifest <path>] [--json]
```

`tools/release_prep.py` verifies `rust/release/service_inputs.py`, bumps host (`rust/release/bump.py`) and `client/app/build.gradle` atomically, assembles 3-tier drafts + `<=500`-char Play Store changelog (`tools/nightjar_notes.py`), audits contributor credits above the fold and zero port-credit leaks (including `client/RELEASE_NOTES.md` when present), writes `review-packet.json` for `prev-tag..HEAD`, and runs local static gates.

## Release-note, link & contributor attribution rules

- Put pending notes in topic fragments (`rust/release/notes.d/<topic>.md`, `client/notes.d/<topic>.md`) on topic branches.
- **Mandatory 3-tier structure** in `rust/RELEASE_NOTES.md` (`## New in <version>`) and `client/RELEASE_NOTES.md` (`## New in <version>`):
  1. **1–2 sentence summary** of what matters most to upgraders.
  2. **What's new** (≤5–6 notable user-facing changes; omit on fix-only patches) and **Fixes** (user-symptom-first one-liners, grouped by platform/area if >4). Use `####` subheadings in `rust/RELEASE_NOTES.md` (`body.md` wraps under `### New in <version>`) and `##` / `###` in `client/RELEASE_NOTES.md` / Nightjar release bodies.
  3. **`<details><summary>Under the hood</summary>`** (collapsed) for protocol opcodes, driver/shader/RLS internals, tuning, and migration/perf details. Omit pure internal refactors and test/CI changes.
- **Cross-repo links:** Always use full GitHub URLs (`https://github.com/RamazanKara/Rubylight/issues/N` or `https://github.com/RamazanKara/nightjar/issues/N`) whenever one repo's release notes reference an issue/PR in the other repo (bare `#N` auto-links to the wrong repo; `nightjar#N` renders as plain text on Rubylight).
- **Contributor PR attribution (Git + notes):** Every merged non-RamazanKara PR since the previous tag (both `RamazanKara/Rubylight` and any `RamazanKara/nightjar` PRs — note `tools/release_prep.py` queries Rubylight PRs automatically, so also verify Nightjar-only PRs) MUST have BOTH:
  1. Proper Git authorship (`Author:` or standalone `Co-authored-by:` trailer — see [merge-pr](../merge-pr/SKILL.md)). Verify `git log <prev-tag>..HEAD --format='%h %an <%ae> | %(trailers:key=Co-authored-by,valueonly)'`.
  2. Bold credit `Thanks to **Name** (@login, #N).` (or full cross-repo URL in place of `#N` when citing the sibling repo) **above the fold** (never inside `<details>`).
- **Port credits stay OUT of release notes and UI** (`NOTICE`, `rust/THIRD_PARTY.md`, code comments, and README credits only). Measured numbers only; never `"Experimental"`.

## Pre-release whole-range review & green CI (mandatory before tagging)

1. Run an independent read-only review of the full `<prev-tag>..<sha>` diff (`review-packet.json`), Git contributor attribution, and assembled 3-tier release notes (host + Nightjar). Fix every finding before tagging.
2. Verify main CI is green on the exact candidate SHA:
   ```sh
   python3 tools/ci.py --json
   gh -R RamazanKara/Rubylight run list --branch main --limit 10
   ```
   Workflows: `rust-windows.yml`, `nightjar-android.yml`, `nightjar-macos.yml`, `nightjar-ios.yml`.

## Host release steps

1. **Service version & reuse rule (`service_inputs.py` / `previous_service.py`):** If anything in `rust/service/`, `rust/core/src/{update_recovery,update_files}.rs`, `rust/core/src/state/file.rs`, `rust/assets/version_info.rs`, or `rust/assets/butterpollo.ico` changed, bump `rust/service/Cargo.toml` and run `python3 rust/release/service_inputs.py --update`. When unchanged, `previous_service.py` reuses the verified `butterpollo-service.exe` to preserve hash reputation.
2. **Bump, polish & audit:** Run `python3 tools/release_prep.py <version>`, polish `## New in <version>` in `rust/RELEASE_NOTES.md`, then re-run `python3 tools/release_prep.py <version> --audit-only`.
3. **Tier 1 Windows gates (interactive desktop session 1, `$env:TEMP="D:\t"; $env:TMP="D:\t"`):**
   ```powershell
   python tools/i18n.py check
   python tools/arch_check.py
   python tools/code_map.py check
   python tools/generated_docs.py --check
   python client/scripts/generate-settings.py --check
   python client/scripts/gen_design_tokens.py --check
   python tools/dev.py test-suite tools
   python tools/dev.py test-suite rust/release
   git diff --check
   cargo fmt -- --check
   pwsh rust/build.ps1
   ```
4. **Signing rules (SignPath vs Certum):**
   - **SignPath (`SIGNPATH_PROJECT`):** requires fresh builds without Rust cache reuse, waits for exact jobs `test` and `lint`, never reuses `main`'s unsigned build.
   - **Certum (`CERTUM_SIGNING=true`):** signs in isolated `certum` job (`release-signing` env); `publish` fails closed unless `certum` succeeded. Without it, `LOCAL_SIGNING=true` leaves a draft for manual `sign-local.ps1`. NVIDIA zip is unsigned and never blocks `publish`.
5. **Tier 2 pre-release hardware validation (MANDATORY before tagging — exit code 3 = AMD hang, stop immediately):**
   - Fast iteration only: `pwsh rust/release/check.ps1 <rc-tag> -Fast -NoInstall -NoUpload` (5-stream `VALIDATION-FAST.json`).
   - Canonical pre-release sign-off (minimize dark full-screen windows on the virtual display before `-VirtualHdr`):
     ```powershell
     pwsh rust/release/check.ps1 <green-main-rc-tag> -NoInstall -NoUpload -VirtualHdr
     ```
     *(If no RC tag exists yet, run `rust/release/e2e.py`, `rust/release/protocol.py`, and `rust/release/soak.ps1 -Mode short` directly against the local `rust/build.ps1` package.)*
   - Run remote-host & attached device checks per [device-checks](../device-checks/SKILL.md).
6. **Tag (by SHA) & post-publish verification:**
   ```sh
   git push origin <green-main-sha>:refs/tags/v<version>
   ```
   After `v<version>` publishes, run `pwsh rust/release/check.ps1 v<version> -VirtualHdr` and `pwsh rust/release/smoke.ps1 -Version v<version>`, verify `VALIDATION.json` + `REAL-CLIENT.json` on the remote release, and verify cross-repo links in the published release body.

## Nightjar release steps

1. Run `python3 tools/release_prep.py <version>` (bumps `client/app/build.gradle` atomically and runs `tools/nightjar_notes.py` for the `<=500`-char Play Store changelog) and write the full 3-tier `## New in <version>` section in `client/RELEASE_NOTES.md` (with full cross-repo URLs). Re-run `python3 tools/release_prep.py <version> --audit-only`.
2. **Release signing:** Never change `applicationId` (`com.butterpollo.client`) or signing key; copy `keystore.properties` from outside the repo only for local release builds, delete immediately, never print/commit, verify `apksigner` SHA-256 `312ed322c7c29d1aec4fae4a3979ebcb557af44d821d7f4746c0968548eb630b`.
3. **Mirror & publish:** CI mirrors `client/` to `RamazanKara/nightjar` via `nightjar-mirror.yml` (`tools/mirror-nightjar.ps1` fallback). `client/.github/workflows/release.yml` extracts `## New in <version>` from `RELEASE_NOTES.md` via `client/scripts/extract_release_notes.py` (falling back to the Play changelog only if absent). Optional exact-SHA `dry_run=true` promotion works on stable tag push (`v<version>`, never RC tags). After publish, verify the GitHub release body and links live.
4. **Google Play upload (`client/.github/workflows/play.yml`):** When `PLAY_AUTO_UPLOAD=false` pauses automatic uploads on GitHub release, dispatch Play production explicitly once approved (pass `-f cancel_in_review=true` only when superseding an in-review release):
   ```sh
   gh -R RamazanKara/nightjar workflow run play.yml -f tag=v<version> [-f cancel_in_review=true]
   ```
