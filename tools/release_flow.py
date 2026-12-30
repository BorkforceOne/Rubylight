"""Read publication evidence and project the current snapshot onto the next safe release steps."""

import release_host
import release_nightjar
from release_prep import release_check as check


def published(project, version, get, *, digest=None, sums=None):
    """Tag presence alone does not establish a public release or any of its assets."""
    source = release_host if project == "host" else release_nightjar
    key, tag = project + "_publication", "v" + version
    release = get(source.REPO, f"releases/tags/{tag}")
    action = f"Inspect the {source.REPO} release workflow for {tag}. Preserve its tag."
    if not isinstance(release, dict) or release.get("tag_name") != tag:
        return [check(key, "unverified", "No matching release confirmed.", action)]
    if (release.get("draft") is not False or not release.get("published_at")
            or release.get("prerelease") is not ("-" in version)):
        return [check(key, "unverified", "Draft, unpublished or wrong release channel.", action)]
    items = release.get("assets")
    if not isinstance(items, list):
        return [check(key, "unverified", "No asset listing.", action)]
    assets = {item["name"]: item for item in items if isinstance(item, dict) and isinstance(item.get("name"), str)
              and item.get("state") == "uploaded" and type(item.get("size")) is int and item["size"] > 0}
    missing = source.published_files(version) - assets.keys()
    if missing:
        return [check(key, "missing", "Incomplete release.", "Check uploads for " + ", ".join(sorted(missing)))]
    if sums and assets["SHA256SUMS"].get("digest") != "sha256:" + sums:
        return [check(key, "unverified", "Published checksums do not confirm the signed driver test marker.",
                      "Compare published SHA256SUMS with the tested signed files.")]
    rows = [check(key, "passed", f"Public {tag} and required package names confirmed.",
                  url=f"https://github.com/{source.REPO}/releases/tag/{tag}")]
    if project == "host":
        # Windows and Linux can ship first. Check the pair once a Mac upload starts.
        mac = release_host.macos_files(version)
        if mac & assets.keys():
            missing = mac - assets.keys()
            rows.append(check("host_macos", "missing" if missing else "passed", "Mac host release assets.",
                              "Check the notarized upload for " + ", ".join(sorted(missing))))
        rows.extend(release_host.published_reports(version, assets, get, digest))
        review = "Verify signed downloads, release notes, links and website. Get approval before deployment."
    else:
        missing = release_nightjar.apple_files(version) - assets.keys()
        rows.append(check("nightjar_apple", "missing" if missing else "passed", "Apple release assets.",
                          "Check Apple test and package runs for " + ", ".join(sorted(missing))))
        review = "Verify downloads and signatures, notes, links, iOS source and Homebrew tap."
    stamp = f"{release['id']}:{release['updated_at']}" if release.get("id") and release.get("updated_at") else None
    rows.append(check(project + "_follow_up", "manual", "Published content review.", review, release_id=stamp))
    return rows


# These dependencies order the work. Only release_status decides which evidence qualifies.
BEFORE_TAG = {
    "candidate": (),
    "tags": (),
    "notes_credits": ("candidate",),
    "review": ("notes_credits",),
    "windows": ("candidate",),
    "main_ci": ("candidate",),
    "driver_update": ("candidate",),
    "host_build": ("candidate",),
    "nightjar_mirror": ("candidate",),
    "nightjar_dry_run": ("nightjar_mirror",),
    "nightjar_provenance": ("nightjar_dry_run",),
    "signing_queue": ("nightjar_dry_run", "host_build"),
    "host_signing": ("tags", "host_build", "main_ci", "notes_credits", "nightjar_dry_run", "signing_queue"),
    "signed_driver_update": ("host_signing",),
    "hardware": ("signed_driver_update",),
    "xinput": ("signed_driver_update",),
    "devices": ("signed_driver_update", "nightjar_mirror"),
}
AFTER_TAG = {
    "host_publication": ("host_tag",),
    "host_validation": ("host_publication",),
    "host_smoke": ("host_validation",),
    "host_follow_up": ("host_publication",),
    "nightjar_publication": ("nightjar_tag",),
    "nightjar_apple": ("nightjar_publication",),
    "nightjar_play": ("nightjar_publication",),
    "nightjar_follow_up": ("nightjar_apple",),
}
DONE = {"passed", "recorded"}


def driver_failure(checks):
    """A signed driver failure needs immediate attention even after a tag appears."""
    return next((row for row in checks
                 if row["id"] == "signed_driver_update" and row["status"] == "failed"), None)


def plan(status):
    """A fresh plan, never an authorization. All open, unblocked rows can be inspected now."""
    rows = {r["id"]: r for r in status["checks"] + status["follow_up"]}
    stages = {}

    def add(row, needs=()):
        key = row["id"]
        stage = {"id": key, "status": row["status"], "needs": list(needs), "next": row.get("next", "")}
        if row.get("url"):
            stage["url"] = row["url"]
        if key == "host_signing" and row["status"] == "missing" and not row.get("url"):
            stage.update(status="manual", next=f"Check notes.py v{status['version']} and signed_files.py others. "
                         "Review login history with the maintainer before signing-check.yml with keep=true and this commit.")
        waiting = [name for name in needs if stages[name]["status"] not in DONE]
        # A failed check can require immediate cleanup even if its prerequisites changed.
        if waiting and stage["status"] != "failed":
            stage.update(status="blocked", next="Wait for " + ", ".join(waiting))
        stages[key] = stage

    # An existing tag takes us to verification. Historic build artifacts can expire.
    tagged = {"host": status["host_tagged"], "nightjar": status["nightjar_tagged"]}
    if not any(tagged.values()):
        for key, needs in BEFORE_TAG.items():
            if key in ("tags", "signing_queue") and key not in rows:
                continue
            add(rows.get(key, check(key, "unverified", "", f"Recheck {key} evidence.")),
                [name for name in needs if name in stages])
    elif failure := driver_failure(status["checks"]):
        add(failure)
    gates = list(stages)
    for project, exists in tagged.items():
        key = project + "_tag"
        target = status["host_sha" if project == "host" else "mirror_sha"]
        if exists and target:
            repo = release_host.REPO if project == "host" else release_nightjar.REPO
            add(check(key, "passed", "Tag observed.", url=f"https://github.com/{repo}/commit/{target}"))
        elif exists is not False:
            add(check(key, "unverified", "", f"Resolve the {project} tag and commit before proceeding."))
        elif any(tagged.values()):
            add(check(key, "manual", "", status["next"] + " Require separate checks and explicit maintainer approval."))
        elif status["status"] == "awaiting_approval" and target:
            action = f"Request explicit maintainer approval for {project} v{status['version']} at {target}."
            add(check(key, "approval", "", action), gates)
        else:
            add(check(key, "blocked", "", status["next"]), gates)
    for key, needs in AFTER_TAG.items():
        if key == "nightjar_play" and "-" in status["version"]:
            continue
        row = rows.get(key, check(key, "unverified", "", f"Recheck {key} evidence."))
        add(row, needs)
    for row in status["follow_up"]:
        if row["id"] not in AFTER_TAG:
            add(row)
    return list(stages.values())


def print_plan(stages):
    for state in ("passed", "recorded"):
        names = [s["id"] for s in stages if s["status"] == state]
        if names:
            print(f"{state:11} {', '.join(names)}")
    blocked = {}
    for row in stages:
        if row["status"] == "blocked":
            blocked.setdefault(row["next"], []).append(row["id"])
        elif row["status"] not in DONE:
            print(f"{row['status']:11} {row['id']}  {row['next']}")
    for reason, names in blocked.items():
        print(f"blocked     {', '.join(names)}  {reason}")
