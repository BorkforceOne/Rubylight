"""Read-only evidence for Nightjar's mirror and release dry run.

The tag workflow alone checks the provenance contents, signatures and file hashes.
Here we check which run and artifacts are available for it to inspect.
"""
import datetime as dt
import re


REPO = "RamazanKara/nightjar"
# Match release.yml's preflight. Linux ARM64 and Decky are optional.
REQUIRED = {"release-provenance", "desktop-linux-x86_64", "windows-release", "android-release", "webos-release"}
JOBS = {"preflight", "desktop-linux x86_64", "desktop-windows x86_64", "desktop-windows arm64",
        "sign-windows", "android", "webos", "release"}


def tagged_commit(get, repo, version):
    """Return (tag exists, commit). A missing lookup is distinct from an empty prefix match."""
    refs = get(repo, f"git/matching-refs/tags/v{version}")
    if not isinstance(refs, list):
        return None, None
    tag = next((r for r in refs if r.get("ref") == f"refs/tags/v{version}"), None)
    if tag is None:
        return False, None
    obj = tag.get("object") or {}
    if obj.get("type") == "tag" and obj.get("sha"):
        obj = (get(repo, f"git/tags/{obj['sha']}") or {}).get("object") or {}
    if obj.get("type") != "commit" or not re.fullmatch("[a-f0-9]{40}", obj.get("sha") or ""):
        return True, None
    return True, obj["sha"]


def _check(name, status, detail, action="", url=None):
    row = dict(id="nightjar_" + name, status=status, detail=detail)
    if action:
        row["next"] = action
    if url:
        row["url"] = url
    return row


def _artifacts(run, get, url):
    """Apply the workflow's 30-minute expiry margin before counting usable copies."""
    def problem(status, detail):
        return _check("dry_run", status, detail, "Review artifact availability with the maintainer.", url)

    data = get(REPO, f"actions/runs/{run['id']}/artifacts?per_page=100")
    items = (data or {}).get("artifacts")
    if items is None or data.get("total_count", len(items)) != len(items) or not run.get("run_attempt"):
        return problem("unverified", "Incomplete artifact listing or missing run attempt.")
    cutoff = dt.datetime.now(dt.timezone.utc) + dt.timedelta(minutes=30)
    usable = {}
    for name in sorted(REQUIRED):
        matches = [a for a in items if a.get("name") == name]
        if not matches:
            return problem("missing", f"No {name} artifact.")
        for item in matches:
            if item.get("expired"):
                continue
            try:
                expires = dt.datetime.fromisoformat(item["expires_at"])
                if expires < cutoff:
                    continue
            except (KeyError, ValueError, TypeError):
                return problem("unverified", f"Unknown expiry for {name}.")
            source = item.get("workflow_run") or {}
            if source.get("id") != run["id"] or source.get("head_sha") != run["head_sha"]:
                return problem("stale", f"{name} belongs to another run or revision.")
            size = item.get("size_in_bytes")
            if item.get("expired") is not False or not item.get("id") or not isinstance(size, int) or size <= 0:
                return problem("unverified", f"Incomplete metadata for {name}.")
            if name in usable:
                return problem("unverified", f"Duplicate {name} artifacts.")
            usable[name] = (expires, item["id"])
        if name not in usable:
            return problem("expired", f"{name} expired or has less than 30 minutes left.")
    first = min(usable.values())[0]
    row = _check("dry_run", "passed", f"Required artifacts listed. First expiry {first:%Y-%m-%d %H:%M %Z}.", url=url)
    ids = [usable[name][1] for name in sorted(REQUIRED)]
    row["evidence_id"] = ":".join(map(str, [run["id"], run["run_attempt"], *ids]))
    return row


def _dry_run(sha, get):
    # As in rc.yml, refreshes of the feeds and tag builds are not dry runs.
    data = get(REPO, "actions/workflows/release.yml/runs?branch=main&event=workflow_dispatch&per_page=20")
    runs = (data or {}).get("workflow_runs")
    if runs is None:
        return _check("dry_run", "unverified", "No workflow data.", "Check read access to Nightjar Actions.")
    run = next((r for r in runs if r.get("head_sha") == sha and r.get("display_title") == "Release dry run"
                and r.get("head_branch") == "main" and r.get("event") == "workflow_dispatch"
                and r.get("path") == ".github/workflows/release.yml"
                and (r.get("head_repository") or {}).get("full_name") == REPO), None)
    if not run or not run.get("id"):
        return _check("dry_run", "missing", f"No recent main dry run for {sha[:12]}.",
                      "Check the Nightjar mirror and release candidate workflows.")
    run_id = run["id"]
    url = f"https://github.com/{REPO}/actions/runs/{run_id}"
    if run.get("status") != "completed":
        return _check("dry_run", "pending", f"Dry run {run_id} is {run.get('status')}.",
                      "Wait for the dry run to finish before signing.", url)
    if run.get("conclusion") != "success":
        return _check("dry_run", "failed", f"Dry run {run_id} ended with {run.get('conclusion')}.",
                      "Review the failure and signing login with the maintainer before any retry.", url)

    data = get(REPO, f"actions/runs/{run_id}/jobs?per_page=100")
    items = (data or {}).get("jobs")
    # Successful jobs may be carried forward. A newer attempt invalidates this snapshot.
    if (not items or data.get("total_count", len(items)) != len(items)
            or any(not 0 < (j.get("run_attempt") or 0) <= (run.get("run_attempt") or 0) for j in items)):
        return _check("dry_run", "unverified", "Incomplete or inconsistent dry run attempts.",
                      "Recheck the latest dry run.", url)
    # Matrix job names continue with the runner, toolchain and dependency revisions.
    jobs = {j["name"].split(",")[0].replace(" (", " "): j for j in items
            if j.get("run_id") == run_id and j.get("head_sha") == sha and j.get("conclusion") == "success"}
    steps = {s["name"] for s in jobs.get("release", {}).get("steps") or [] if s.get("conclusion") == "success"}
    missing = (JOBS - jobs.keys()) | ({"Generate release provenance", "Upload release provenance"} - steps)
    if missing:
        return _check("dry_run", "unverified", "No success for " + ", ".join(sorted(missing)),
                      "Check the dry run's build, signing and provenance steps.", url)
    row = _artifacts(run, get, url)
    if row["status"] == "passed":
        current = get(REPO, f"actions/runs/{run_id}") or {}
        if any(current.get(key) != run[key] for key in ("id", "head_sha", "run_attempt", "status", "conclusion")):
            return _check("dry_run", "unverified", "The dry run changed during inspection.",
                          "Recheck the latest dry run.", url)
    return row


def inspect(host_sha, client_tree, version, get):
    """Resolve the exact client/ tree on Nightjar. A published tag takes precedence over moving main."""
    follow_up = [
        _check("apple", "manual", "Apple packages follow the release.",
               "Verify the DMG, both IPAs, Apple checksums, source feed and Homebrew tap."),
        _check("play", "manual", "Play approval is separate.",
               "Confirm beta approval and maintainer authorization before production."),
    ]
    tagged, tag_sha = tagged_commit(get, REPO, version)
    ref = f"v{version}" if tagged else "main"
    revision = "main" if tagged is False else tag_sha
    commit = (get(REPO, f"commits/{revision}") or {}) if revision else {}
    sha = commit.get("sha")
    tree = ((commit.get("commit") or {}).get("tree") or {}).get("sha")
    if not re.fullmatch("[a-f0-9]{40}", sha or "") or not tree or not client_tree:
        mirror = _check("mirror", "unverified", "No comparable Nightjar commit and client tree.",
                        "Check access to the mirror and the selected Rubylight revision.")
    elif tree != client_tree or (tagged and sha != tag_sha):
        mirror = _check("mirror", "stale", f"Nightjar {ref} differs from {host_sha[:12]}:client.",
                        "Check the release commit and the Nightjar mirror run.")
    else:
        mirror = _check("mirror", "passed", f"Nightjar {ref} matches {host_sha[:12]}:client.",
                        url=f"https://github.com/{REPO}/commit/{sha}")
    checks = [mirror]
    if mirror["status"] != "passed":
        sha = None
    elif "-" in version:
        checks.append(_check("dry_run", "manual", "Only stable tags can promote dry runs.",
                             "Review the prerelease build separately."))
    else:
        dry = _dry_run(sha, get)
        checks.append(dry)
        if dry["status"] == "passed":
            manual = _check("provenance", "manual", "Artifact metadata alone cannot establish promotion eligibility.",
                            "Verify the dry run's provenance manifest, file hashes and signatures before promotion.", dry["url"])
            checks.append(dict(manual, evidence_id=dry["evidence_id"]))
    return dict(mirror_sha=sha, tagged=tagged, checks=checks, follow_up=follow_up)
