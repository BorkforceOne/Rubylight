"""Read the candidate, review, CI and artifact evidence again on every release handoff."""

import json
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

import release_flow
import release_host
import release_nightjar
import release_prep as prep
from release_prep import release_check as check

# These are required even if a push filter skipped them. Consume the JSON contract
# without importing the CI runner (which can also dispatch and retry work).
RELEASE_BUILDS = {"Rubylight Windows", "Nightjar Android", "Nightjar Windows", "Nightjar webOS"}


def _object(value):
    return value if isinstance(value, dict) else {}


def _read(path):
    try:
        return _object(json.loads(path.read_text(encoding="utf-8-sig")))
    except (OSError, ValueError):
        return {}


def _get(repo, path):
    try:
        headers = ["-H", "Accept: application/octet-stream"] if path.startswith("releases/assets/") else []
        result = prep.run_cmd(["gh", "api", "--method", "GET", *headers, f"repos/{repo}/{path}"], prep.ROOT, timeout=30)
        if result.returncode == 0:
            return json.loads(result.stdout.lstrip("\ufeff"))
    except (OSError, ValueError, subprocess.TimeoutExpired):
        pass
    return None


def _ci(root):
    # The poll can exit 1 for an optional Mac job. Only the verified batch verdict counts.
    try:
        command = [sys.executable, "-B", str(prep.ROOT / "tools/ci.py"), "main", "--no-wait", "--json"]
        result = prep.run_cmd(command, root, timeout=120)
        return _object(json.loads(result.stdout))
    except (OSError, ValueError, subprocess.TimeoutExpired):
        return {}


def audit(root, manifest, version, head):
    action = f"Check final notes and credits, then run python3 tools/release_prep.py {version} --audit-only on the clean commit."
    if not manifest:
        return check("notes_credits", "missing", "No readable preparation manifest.", action)
    if manifest.get("version") != version or manifest.get("head_sha") != head:
        return check("notes_credits", "stale", "Manifest belongs to another version or commit.", action)
    steps = _object(manifest.get("steps"))
    audit = _object(steps.get("audit"))
    gates = _object(steps.get("gates"))
    if audit.get("ok") is False or gates.get("ok") is False:
        return check("notes_credits", "failed", "Credit audit or static gates failed.", action)
    if not (manifest.get("audited_sha") == head and audit.get("ok") is True
            and audit.get("final_notes") is True and audit.get("gh_used") is True
            and gates.get("ok") is True and gates.get("skipped") is False):
        return check("notes_credits", "unverified", "Need both final notes, GitHub credits and full static gates.", action)
    previous = manifest.get("prev_tag")
    if not isinstance(previous, str) or not prep.STABLE_TAG_RE.fullmatch(previous):
        return check("notes_credits", "unverified", "Missing previous release tag.", action)
    rc, base, _ = prep.git_stdout(root, "rev-parse", "--verify", f"refs/tags/{previous}^{{commit}}")
    if rc or base.strip() != manifest.get("audit_base"):
        return check("notes_credits", "stale", "The audited release range has changed.", action)
    return check("notes_credits", "passed", "Clean audit of both projects and static gates.", action)


def builds(batch, head):
    action = "Inspect python3 tools/ci.py main --no-wait --json for this commit."
    if not batch or batch.get("branch") != "main":
        return check("main_ci", "unverified", "No main CI snapshot.", action)
    if batch.get("head_sha") != head or batch.get("sha") != head:
        return check("main_ci", "stale", "Candidate and current main differ.", action)
    verdict = batch.get("readiness")
    if batch.get("ready") is not True or verdict != "ready":
        status = {"in_progress": "pending", "failed": "failed", "missing": "missing"}.get(verdict, "unverified")
        return check("main_ci", status, f"Required checks {verdict or 'unknown'}.", action)
    missing = RELEASE_BUILDS.difference(batch.get("expected", []))
    if missing:
        return check("main_ci", "missing", "Release needs " + ", ".join(sorted(missing)), action)
    return check("main_ci", "passed", ", ".join(batch["expected"]), action)


def record(row, evidence, matches):
    """Distinguish a human's recorded check from one independently verified here."""
    if not row or row["status"] != "manual":
        return
    entry = _object(evidence.get(row["id"]))
    if not entry:
        return
    if not matches:
        row.update(status="stale", detail="Manual evidence belongs to another candidate or artifact.")
    elif entry.get("passed") is False:
        row.update(status="failed", detail="Manual check failed.")
    elif entry.get("passed") is True and isinstance(entry.get("reference"), str) and entry["reference"].strip():
        row.update(status="recorded", detail="Manual result recorded.", reference=entry["reference"])
        row.pop("next")


def _host(get, head, version):
    tagged, commit = release_nightjar.tagged_commit(get, release_host.REPO, version)
    sha = commit if tagged else head
    return tagged, sha, release_host.inspect(sha, version, get)["checks"]


def candidate(root, version, head, clean):
    subject = prep.git_stdout(root, "log", "-1", "--format=%s", head)[1]
    host, client = prep.read_cargo_version(root), prep.read_gradle_version(root)[0]
    if not clean:
        return check("candidate", "stale", "Checkout changed or dirty.", "Select a clean release commit.")
    if host != version or client != version or not subject.startswith(f"release({version}):"):
        return check("candidate", "stale", f"Rubylight {host}, Nightjar {client}.",
                     f"Select the release({version}): commit with both final versions.")
    return check("candidate", "passed", f"Both versions are {version}.")


def outstanding(rows):
    return [row for row in rows if row["status"] not in ("passed", "recorded")]


def snapshot(root, version, manifest_path, evidence_path=None, offline=False):
    _, sha, _ = prep.git_stdout(root, "rev-parse", "--verify", "HEAD")
    head = sha.strip()
    rc, tree, _ = prep.git_stdout(root, "rev-parse", "--verify", head + ":client")
    if not head or rc:
        raise ValueError("status needs a checkout with a committed client/ tree")
    tree = tree.strip()
    clean = prep.clean_head(root) == head
    get = (lambda *_: None) if offline else _get
    with ThreadPoolExecutor(max_workers=2) as pool:
        host = pool.submit(_host, get, head, version)
        nightjar = pool.submit(release_nightjar.inspect, head, tree, version, get)
        batch = {} if offline else _ci(root)
        tagged, host_sha, host_rows = host.result()
        nj = nightjar.result()
    clean = clean and prep.clean_head(root) == head
    manifest = _read(manifest_path)
    checks = [
        candidate(root, version, head, clean),
        audit(root, manifest, version, head),
        check("review", "manual", "Independent review outstanding.",
              "Get independent review of the full range, both notes and attribution in both repositories."),
        check("windows", "manual", "Interactive Windows checks outstanding.",
              "Verify the Windows static checks, tools and release test suites, cargo fmt and rust/build.ps1."),
        builds(batch, head),
    ]
    if tagged is None or (tagged and not host_sha) or nj["tagged"] is None:
        checks.append(check("tags", "unverified", "Cannot establish both tag targets.", "Check read access to both repositories."))
    checks.extend(nj["checks"])
    checks.extend(host_rows)
    evidence = _read(evidence_path) if evidence_path else {}

    def matches(**fields):
        return all(value and evidence.get(key) == value for key, value in fields.items())

    rows = {r["id"]: r for r in checks}
    if (tagged is False and nj["tagged"] is False and rows.get("host_signing", {}).get("status") == "missing"
            and rows.get("nightjar_dry_run", {}).get("status") == "passed"):
        checks.append(release_host.signing_queue(get))
    same = matches(host_sha=host_sha, version=version, client_tree=tree, candidate_sha=head)
    mirror = same and matches(mirror_sha=nj["mirror_sha"])
    signed = same and matches(artifact_id=rows.get("host_signing", {}).get("artifact_id"),
                              sha256sums=rows.get("signed_driver_update", {}).get("sha256sums"))
    record(rows["review"], evidence, same and matches(audit_base=manifest.get("audit_base")))
    record(rows["windows"], evidence, same)
    record(rows.get("driver_update"), evidence, same)
    proof = rows.get("nightjar_provenance", {})
    record(proof, evidence, mirror and matches(evidence_id=proof.get("evidence_id")))
    record(rows.get("signed_driver_update"), evidence, signed)
    report = {}
    if evidence_path:
        local = evidence_path.with_name("VALIDATION-LOCAL.json")
        report = _read(local if local.exists() else evidence_path.with_name("VALIDATION.json"))
    hardware = release_host.validation(report, version, evidence.get("host_sha256"))
    if report and not signed:
        hardware.update(status="stale", detail="Cannot match validation to this candidate and signed artifact.",
                        next="Confirm the signed test marker, artifact and tested host SHA-256.")
    if hardware["status"] == "missing":
        hardware["next"] = ("Check full isolated check.ps1 -Package -NoInstall -VirtualHdr results and host SHA-256. "
                            "AMD exit 3 means stop and investigate. Never retry.")
    checks.append(hardware)
    for name, detail, action in [
        ("xinput", "Real-PC XInput and driver replacement",
         "Check real-PC XInput results. Obtain maintainer approval each time before installation or driver replacement."),
        ("devices", "Device checks and applicable soak",
         "Verify device and soak results on the tested package. Stop on AMD exit 3 and never retry."),
    ]:
        row = check(name, "manual", detail, action)
        record(row, evidence, signed and mirror)
        checks.append(row)

    follow = nj["follow_up"]
    if tagged and host_sha:
        marker = rows.get("signed_driver_update", {}).get("sha256sums")
        follow.extend(release_flow.published("host", version, get, sums=marker,
                                             digest=evidence.get("host_sha256") if signed else None))
    if nj["tagged"] and nj["mirror_sha"]:
        follow = [r for r in follow if r["id"] != "nightjar_apple"]
        follow.extend(release_flow.published("nightjar", version, get))
    for row in follow:
        if row["id"] in ("host_follow_up", "nightjar_follow_up"):
            project = row["id"].removesuffix("_follow_up")
            valid = same if project == "host" else mirror
            record(row, evidence, valid and matches(**{project + "_release_id": row["release_id"]}))
    if batch.get("sha") == head:
        for name, result in batch.get("optional", {}).items():
            state = {"success": "passed", "missing": "missing", "in_progress": "pending", "queued": "pending",
                     "waiting": "pending", "pending": "pending"}.get(result, "failed")
            follow.append(check(name, state, result, f"Review {name} separately."))
    blocked = outstanding(checks)
    if tagged and nj["tagged"]:
        state, action = "tagged", "Both tags exist. Verify the published assets and post-release checks."
    elif tagged or nj["tagged"]:
        state = "split"
        existing = "Rubylight" if tagged else "Nightjar"
        action = f"{existing} is tagged. Preserve that tag and verify the other project's release separately."
    elif blocked:
        state, action = "blocked", blocked[0]["next"]
    else:
        state, action = "awaiting_approval", "Review the evidence and request explicit maintainer approval for each tag."
    if failure := release_flow.driver_failure(checks):
        action = failure["next"]
    return dict(version=version, candidate_sha=head, host_sha=host_sha, client_tree=tree, mirror_sha=nj["mirror_sha"],
                audit_base=manifest.get("audit_base"), approval="explicit maintainer decision required for each new tag",
                host_tagged=tagged, nightjar_tagged=nj["tagged"], checks=checks, follow_up=follow,
                status=state, next=action)


def evidence_template(status):
    """Only copy identifiers verified for this candidate, never prior results."""
    rows = {row["id"]: row for row in status["checks"]}
    if rows["candidate"]["status"] != "passed":
        return {}
    fields = {key: status[key] for key in ("version", "candidate_sha", "client_tree")}
    if rows["notes_credits"]["status"] == "passed":
        fields["audit_base"] = status["audit_base"]
    # With unknown tag state, host_sha is just a provisional lookup against HEAD.
    if status["host_tagged"] is not None and status["host_sha"]:
        fields["host_sha"] = status["host_sha"]
        if rows.get("host_signing", {}).get("status") == "passed":
            fields["artifact_id"] = rows["host_signing"]["artifact_id"]
            marker = rows.get("signed_driver_update", {}).get("sha256sums")
            if marker:
                fields["sha256sums"] = marker
    if status["mirror_sha"]:
        fields["mirror_sha"] = status["mirror_sha"]
        proof = rows.get("nightjar_provenance", {}).get("evidence_id")
        if proof:
            fields["evidence_id"] = proof
    for row in status["follow_up"]:
        if row.get("release_id"):
            fields[row["id"].removesuffix("_follow_up") + "_release_id"] = row["release_id"]
    return fields


def print_compact(status):
    groups = {}
    rows = outstanding(status["checks"])
    for row in rows:
        groups.setdefault(row["status"], []).append(row["id"])
    for state, names in groups.items():
        print(f"{state:11} {', '.join(names)}")
    if rows:
        print(f"{rows[0]['id']}  {rows[0]['detail']}")
    follow = outstanding(status["follow_up"])
    if follow:
        print("Separate follow-up  " + ", ".join(f"{r['id']} ({r['status']})" for r in follow))


def report(root, version, manifest, evidence, offline, as_json, *, compact=False, template=False, flow=False):
    status = snapshot(root, version, manifest, evidence, offline)
    if flow:
        status["flow"] = release_flow.plan(status)
    if as_json or template:
        print(json.dumps(evidence_template(status) if template else status, indent=2))
    else:
        print(f"Release {version}  {status['status']}  {status['candidate_sha']}")
        if flow:
            release_flow.print_plan(status["flow"])
        elif compact:
            print_compact(status)
        else:
            for key in ("host_sha", "client_tree", "mirror_sha"):
                print(f"{key:14} {status[key] or 'unverified'}")
            for group in ("checks", "follow_up"):
                if group == "follow_up":
                    print("Separate follow-up")
                for row in status[group]:
                    print(f"{row['status']:11} {row['id']}  {row['detail']}")
        if not flow:
            print("Next  " + status["next"])
    return 0 if status["status"] == "awaiting_approval" else 1
