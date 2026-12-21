---
name: merge-pr
description: Review, rebase or cherry-pick, properly attribute (Git Author / Co-authored-by), verify, credit in release notes, and close a contributor pull request on Rubylight or Nightjar.
---

# Land a Contributor Pull Request

Use this skill whenever reviewing, adapting, cherry-picking, or merging a pull request from anyone other than RamazanKara on `RamazanKara/Rubylight` or `RamazanKara/nightjar`.

## 1. Inspect & audit in a clean worktree

1. Inspect the PR metadata, commits, author identity, and review comments:
   ```bash
   gh -R <repo> pr view <N> --json number,title,author,commits,body,comments,reviews
   gh -R <repo> pr diff <N>
   ```
2. Check Nightjar mirror PRs (`RamazanKara/nightjar`) against `Rubylight/client/` — **always apply edits inside `Rubylight/client/`**, never directly in the mirrored repo.
3. Work in a clean git worktree branched from `origin/main` (never dirty the root `main` checkout).
4. Evaluate against repo invariants (`AGENTS.md` / `client/AGENTS.md`): Moonlight `PROTOCOL_VERSION` compatibility, `HostCapabilities` gating (never host brand), cross-OS `#[cfg(...)]` hygiene, no third-party host workarounds in Nightjar, no `"Experimental"` or mod names in UI/notes, and no silent fallbacks.

## 2. Preserve Git authorship (MANDATORY)

Every landed contributor PR MUST show proper Git authorship so GitHub attributes the contribution accurately:

- **Preferred (single/clean cherry-pick):** Preserve the contributor's commit author (`git cherry-pick` or `git commit --author="Full Name <email>"`), using the exact name/email from the PR's commits (or `<login>@users.noreply.github.com` if private).
- **Squashed, adapted, or co-edited commit:** Keep `Author:` as the contributor when it is primarily their patch, OR add a **standalone trailer line** in the final paragraph of the commit message (separated by a blank line, **never** inline inside a bullet list):
  ```text
  Co-authored-by: Full Name <email>
  ```
- **Verify before pushing:**
  ```bash
  git log -n 5 --format='%h %an <%ae> | %(trailers:key=Co-authored-by,valueonly)'
  ```
  Confirm every non-RamazanKara PR commit has the contributor in either `%an <%ae>` or `Co-authored-by`.

## 3. Add the release-note fragment (above the fold)

- Host change: `rust/release/notes.d/<topic>.md`.
- Nightjar change: `client/notes.d/<topic>.md` (`## en` and/or `## desktop`).
- End the user-facing bullet with bold credit: `Thanks to **Name** (@login, #N).` (use full cross-repo URLs if a Rubylight note references a Nightjar PR or vice versa). Never put contributor credits inside `<details>`, and never put port credits in release notes.

## 4. Verify & review before pushing

- Run Tier 0 local verification (warm `sccache` default):
  ```bash
  python3 tools/dev.py check --local
  python3 tools/code_map.py check
  python3 tools/arch_check.py --check-stale
  git diff --check
  ```
- Run Tier 1 Windows verification (Windows worker) whenever `rust/windows/*`, `rust/host/*`, `rust/service`, `rust/setup`, or Windows-gated desktop code changed; check `#[cfg(target_os = "windows")]` vs `#[cfg(any(test, target_os = "windows"))]` so non-Windows clippy does not hit `dead_code`.
- Run an independent read-only adversarial review before merging multi-PR waves or non-trivial patches.

## 5. Close & thank the contributor (once landed on `main`)

- Close the PR without asking with a concise thank-you naming the exact landed commit SHA (and noting it ships in the next build):
  ```bash
  gh -R <repo> pr close <N> --comment "Merged in <sha> — thank you! This will ship in the next build."
  ```
- Clean up the temporary worktree and local branch immediately after merge.
