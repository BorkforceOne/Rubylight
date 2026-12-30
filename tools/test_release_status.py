"""Release handoffs must survive interruptions without certifying a different build."""

import contextlib
import copy
import io
import json
import pathlib
import shutil
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import ci
import release_flow as flow
import release_prep as prep
import release_status as status
from release_host import e2e_result
from test_release_prep import _git, _init_fixture_repo


class Handoff(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Reuse the committed history. Each case gets private evidence files.
        cls.root = pathlib.Path(cls.enterClassContext(tempfile.TemporaryDirectory())).resolve()
        cls.version, _ = _init_fixture_repo(cls.root)
        cls.base = _git(cls.root, "rev-parse", "HEAD")
        _git(cls.root, "tag", "v1.0.0")
        _git(cls.root, "commit", "--allow-empty", "-q", "-m", f"release({cls.version}): candidate")
        cls.head, cls.tree = _git(cls.root, "rev-parse", "HEAD", "HEAD:client").splitlines()

    def dirty_checkout(self):
        path = self.root / "uncommitted"
        self.addCleanup(path.unlink, missing_ok=True)
        path.write_text("different")

    def setUp(self):
        base = pathlib.Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.path = base / "manifest.json"
        self.evidence = base / "evidence.json"
        self.report = base / "VALIDATION.json"
        self.manifest = dict(version=self.version, head_sha=self.head, audited_sha=self.head,
                             prev_tag="v1.0.0", audit_base=self.base,
                             steps=dict(audit=dict(ok=True, final_notes=True, gh_used=True),
                                        gates=dict(ok=True, skipped=False)))
        self.batch = dict(branch="main", sha=self.head, head_sha=self.head, ready=True, readiness="ready",
                          expected=[ci.WORKFLOW_NAMES[k] for k in ("host", "android", "windows", "webos")],
                          optional={"Nightjar macOS": "failure"}, exit_code=1)
        self.host = (False, self.head, [
            dict(id="host_build", status="passed"), dict(id="driver_update", status="passed"),
            dict(id="host_signing", status="passed", artifact_id=8),
            dict(id="signed_driver_update", status="manual", sha256sums="b" * 64, next="Verify signed files.")])
        self.client = dict(tagged=False, mirror_sha="a" * 40, follow_up=[], checks=[
            dict(id="nightjar_mirror", status="passed"), dict(id="nightjar_dry_run", status="passed"),
            dict(id="nightjar_provenance", status="manual", evidence_id="1:2:3", next="Verify provenance.")])
        self.record = dict(version=self.version, host_sha=self.head, candidate_sha=self.head, client_tree=self.tree,
                           audit_base=self.base,
                           mirror_sha="a" * 40, evidence_id="1:2:3", artifact_id=8, sha256sums="b" * 64,
                           host_sha256="c" * 64)
        for key in ("review", "windows", "nightjar_provenance", "signed_driver_update", "devices", "xinput"):
            self.record[key] = dict(passed=True, reference="evidence for " + key)
        protocol = e2e_result.LAUNCH_CHECKS | e2e_result.PAIRING_CHECKS | e2e_result.WORKSTATION_CHECKS
        self.validation = dict(version=self.version, host_sha256="c" * 64, profile="full", real_client="skipped", end_to_end=dict(
            streams=[dict(case=case, passed=True, codec="hevc" if case.startswith("hevc") else case,
                          mode="2560x1440x144" if case == "hevc-144" else "1920x1080x60",
                          vrr=case == "hevc-vrr", recovery_requests=case == "hevc-recovery",
                          audio_continuous=1, motion_coverage=1) for case in e2e_result.RELEASE_MATRIX],
            skipped_streams=[], skipped_for_display=[], protocol_checks=dict.fromkeys(protocol, True)))

    def snapshot(self, get=None):
        for path, obj in ((self.path, self.manifest), (self.evidence, self.record), (self.report, self.validation)):
            path.write_text(json.dumps(obj), encoding="utf-8")
        with (mock.patch.object(status, "_get", return_value=None, side_effect=get),
              mock.patch.object(status, "_host", return_value=copy.deepcopy(self.host)),
              mock.patch.object(status, "_ci", return_value=self.batch),
              mock.patch.object(status.release_nightjar, "inspect", return_value=copy.deepcopy(self.client))):
            return status.snapshot(self.root, self.version, self.path, self.evidence)

    def test_offline_cli_never_runs_preparation_or_updates_the_manifest(self):
        for contents in (None, "[]", "{"):
            if contents:
                self.path.write_text(contents, encoding="utf-8")
            output = io.StringIO()
            args = ["--root", str(self.root), "--status", "--manifest", str(self.path), "--json", "--no-gh"]
            with (mock.patch.object(prep, "run_release_prep", side_effect=AssertionError),
                  mock.patch.object(status, "_get", side_effect=AssertionError),
                  mock.patch.object(status, "_ci", side_effect=AssertionError),
                  contextlib.redirect_stdout(output)):
                self.assertEqual(prep.main(args), 1)
            self.assertEqual(json.loads(output.getvalue())["status"], "blocked")
            self.assertEqual(self.path.read_text() if contents else self.path.exists(), contents or False)
            self.assertFalse((self.path.parent / "review-packet.json").exists())
            self.assertEqual(prep.clean_head(self.root), self.head)
        for options in (["--status", "--skip-gates"], ["--compact"], ["--evidence-template"], ["--flow"],
                        ["--flow", "--status", "--compact"], ["--status", "--flow", "--evidence-template"],
                        ["--status", "--compact", "--json"], ["--status", "--evidence-template", "--compact"],
                        ["--status", "--evidence-template", "--evidence", str(self.evidence)]):
            with self.subTest(options=options), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                prep.main(options)

    def test_offline_handoff_cannot_invent_remote_ids_or_refresh_a_stale_audit(self):
        self.manifest["head_sha"] = self.base
        contents = json.dumps(self.manifest)
        self.path.write_text(contents, encoding="utf-8")
        args = ["--root", str(self.root), "--status", "--manifest", str(self.path), "--no-gh"]
        template, compact = io.StringIO(), io.StringIO()
        with (mock.patch.object(prep, "run_release_prep", side_effect=AssertionError),
              mock.patch.object(status, "_get", side_effect=AssertionError),
              mock.patch.object(status, "_ci", side_effect=AssertionError)):
            with contextlib.redirect_stdout(template):
                self.assertEqual(prep.main([*args, "--evidence-template"]), 1)
            with contextlib.redirect_stdout(compact):
                self.assertEqual(prep.main([*args, "--compact", "--evidence", str(self.evidence)]), 1)
        self.assertEqual(json.loads(template.getvalue()), dict(version=self.version, candidate_sha=self.head,
                                                              client_tree=self.tree))
        self.assertIn("Manifest belongs to another", compact.getvalue())
        self.assertIn("--audit-only", compact.getvalue())
        self.assertIn("main_ci", compact.getvalue())
        self.assertNotIn("passed", compact.getvalue())
        self.assertEqual(self.path.read_text(), contents)
        self.assertFalse(self.evidence.exists())
        self.assertEqual(prep.clean_head(self.root), self.head)

    def test_evidence_template_cannot_transfer_results_or_pass_as_evidence(self):
        template = status.evidence_template(self.snapshot())
        expected = ("version", "candidate_sha", "client_tree", "audit_base", "host_sha", "mirror_sha",
                    "artifact_id", "sha256sums", "evidence_id")
        self.assertEqual(template, {field: self.record[field] for field in expected})
        self.record = template
        result = self.snapshot()
        self.assertEqual(result["status"], "blocked")
        self.assertNotIn("recorded", [row["status"] for row in result["checks"]])
        self.dirty_checkout()
        self.assertEqual(status.evidence_template(self.snapshot()), {})

    def test_compact_keeps_approval_and_follow_up_separate(self):
        result = self.snapshot()
        output = io.StringIO()
        with mock.patch.object(status, "snapshot", return_value=result), contextlib.redirect_stdout(output):
            self.assertEqual(prep.main([self.version, "--status", "--compact", "--evidence", str(self.evidence)]), 0)
        self.assertIn("awaiting_approval", output.getvalue())
        self.assertIn("Separate follow-up  Nightjar macOS (failed)", output.getvalue())
        self.assertIn(result["next"], output.getvalue())
        self.assertNotIn("recorded", output.getvalue())

    def test_recheck_on_resume_and_never_approve(self):
        self.assertEqual(status.RELEASE_BUILDS, set(self.batch["expected"]))
        result = self.snapshot()
        self.assertEqual(result["status"], "awaiting_approval")
        self.assertIn("approval", result["next"])
        self.assertEqual(result["follow_up"][0]["detail"], "failure")
        self.assertEqual(result["follow_up"][0]["status"], "failed")
        self.assertIn("recorded", [row["status"] for row in result["checks"]])
        for obj, key, new in [(self.batch, "head_sha", "d" * 40), (self.batch, "ready", False),
                              (self.batch, "expected", ["Rubylight Windows"]),
                              (self.manifest, "audited_sha", None), (self.manifest["steps"]["audit"], "gh_used", False),
                              (self.manifest["steps"]["gates"], "skipped", True), (self.record["review"], "passed", False),
                              (self.record, "windows", {}), (self.record, "audit_base", "d" * 40),
                              (self.record, "candidate_sha", "e" * 40), (self.record, "client_tree", "e" * 40),
                              (self.record, "mirror_sha", "e" * 40), (self.record, "artifact_id", 9),
                              (self.record, "evidence_id", "1:3:4"), (self.record, "sha256sums", "d" * 64)]:
            with self.subTest(key=key):
                old, obj[key] = obj[key], new
                self.assertEqual(self.snapshot()["status"], "blocked")
                obj[key] = old
        self.dirty_checkout()
        self.assertEqual(self.snapshot()["status"], "blocked")

    def stages(self, get=None):
        return {r["id"]: r for r in flow.plan(self.snapshot(get))}

    def test_flow_orders_parallel_work_and_never_grants_approval(self):
        self.record["approval"] = True
        stages = self.stages()
        self.assertEqual(stages["review"]["status"], "recorded")
        self.assertEqual(stages["hardware"]["status"], "passed")
        self.assertEqual(stages["Nightjar macOS"]["status"], "failed")
        for project, target in (("host", self.head), ("nightjar", self.client["mirror_sha"])):
            tag = stages[project + "_tag"]
            self.assertEqual(tag["status"], "approval")
            self.assertIn(target, tag["next"])
            self.assertEqual(stages[project + "_publication"]["status"], "blocked")
        del self.record["windows"]
        self.batch.update(ready=False, readiness="in_progress")
        stages = self.stages()
        self.assertEqual(stages["windows"]["status"], "manual")
        self.assertEqual(stages["main_ci"]["status"], "pending")
        for key in ("host_signing", "signed_driver_update", "hardware", "host_tag", "nightjar_tag"):
            self.assertEqual(stages[key]["status"], "blocked")

    def test_failed_driver_test_keeps_cleanup_visible_when_main_ci_is_unavailable(self):
        self.batch.clear()
        cleanup = "Stop and arrange immediate removal of failed signed files."
        self.host[2][-1] = dict(id="signed_driver_update", status="failed", next=cleanup)
        stages = self.stages()
        self.assertEqual(stages["main_ci"]["status"], "unverified")
        self.assertEqual(stages["host_signing"]["status"], "blocked")
        self.assertEqual(stages["signed_driver_update"]["status"], "failed")
        self.assertEqual(stages["signed_driver_update"]["next"], cleanup)
        self.assertEqual(stages["host_tag"]["status"], "blocked")
        self.client["tagged"] = True
        for tagged in (False, True):
            self.host = (tagged, *self.host[1:])
            status = self.snapshot()
            self.assertEqual(status["next"], cleanup)
            stages = {row["id"]: row for row in flow.plan(status)}
            self.assertEqual(stages["nightjar_tag"]["status"], "passed")
            self.assertEqual(stages["signed_driver_update"]["status"], "failed")
            self.assertEqual(stages["signed_driver_update"]["next"], cleanup)

    def test_serial_signing_requires_a_clear_login_queue(self):
        self.host[2][2:] = [dict(id="host_signing", status="missing", next="Inspect sign attempts.")]
        dry = self.client["checks"][1]
        dry.update(status="pending", next="Wait for Nightjar.")
        self.assertEqual(self.stages()["host_signing"]["status"], "blocked")
        dry.update(status="passed")
        self.assertEqual(self.stages()["signing_queue"]["status"], "unverified")
        self.assertEqual(self.stages()["host_signing"]["status"], "blocked")
        runs = [dict(id=4, status="in_progress")]
        get = lambda repo, path: dict(workflow_runs=runs if "rc.yml" in path else [])
        busy = self.stages(get)
        self.assertEqual(busy["signing_queue"]["status"], "pending")
        self.assertEqual(busy["host_signing"]["status"], "blocked")
        runs[0]["status"] = "completed"
        self.assertIn("signed_files.py others", self.stages(get)["host_signing"]["next"])

    def test_flow_cli_offline_never_fetches_or_claims_approval(self):
        args = ["--root", str(self.root), "--status", "--flow", "--no-gh", "--manifest", str(self.path)]
        for flag in ([], ["--json"]):
            output = io.StringIO()
            with (mock.patch.object(prep, "run_release_prep", side_effect=AssertionError),
                  mock.patch.object(status, "_get", side_effect=AssertionError),
                  mock.patch.object(status, "_ci", side_effect=AssertionError),
                  contextlib.redirect_stdout(output)):
                self.assertEqual(prep.main([*args, *flag]), 1)
            if flag:
                result = json.loads(output.getvalue())
                self.assertEqual(result["flow"], flow.plan(result))
                self.assertNotIn("approval", {r["status"] for r in result["flow"]})
            else:
                self.assertIn("main_ci", output.getvalue())
                self.assertNotIn("keep=true", output.getvalue())
        self.assertFalse(self.path.exists())

    def test_remote_report_uses_get_only_and_accepts_a_utf8_bom(self):
        result = mock.Mock(returncode=0, stdout='\ufeff{"passed": false}')
        with mock.patch.object(prep, "run_cmd", return_value=result) as run:
            self.assertEqual(status._get("org/repo", "releases/assets/42"), {"passed": False})
        self.assertEqual(run.call_args.args[0], ["gh", "api", "--method", "GET", "-H",
                                                 "Accept: application/octet-stream", "repos/org/repo/releases/assets/42"])

    def test_split_host_needs_public_assets_matching_install_and_smoke(self):
        self.host = (True, self.head, self.host[2])
        stages = self.stages()
        self.assertEqual(stages["host_publication"]["status"], "unverified")
        self.assertEqual(stages["nightjar_tag"]["status"], "manual")
        self.assertNotIn("host_signing", stages)
        release = self.publication(status.release_host.published_files(self.version) | {"VALIDATION.json", "REAL-CLIENT.json"})
        installed = dict(reported_version=self.version, setup_exit=0, host_sha256=self.record["host_sha256"])
        reports = {"VALIDATION.json": dict(self.validation, installed=True, installation=installed),
                   "REAL-CLIENT.json": dict(passed=True, runs=[
                       dict(passed=True, host_version=self.version, codec=c, failures=[]) for c in ("AV1", "HEVC")])}

        def get(repo, path):
            self.assertEqual(repo, status.release_host.REPO)
            if path == f"releases/tags/v{self.version}":
                return release
            return reports[release["assets"][int(path.split("/")[-1])]["name"]]

        stages = self.stages(get)
        for key in ("host_publication", "host_validation", "host_smoke"):
            self.assertEqual(stages[key]["status"], "passed")
        self.assertEqual(stages["host_follow_up"]["status"], "manual")
        self.assertNotIn("host_macos", stages)
        image, checksum = sorted(status.release_host.macos_files(self.version))
        release["assets"].append(dict(name=image, state="uploaded", size=100))
        self.assertEqual(self.stages(get)["host_macos"]["status"], "missing")
        release["assets"].append(dict(name=checksum, state="uploaded", size=100))
        self.assertEqual(self.stages(get)["host_macos"]["status"], "passed")
        self.record["artifact_id"] = 42
        self.assertEqual(self.stages(get)["host_validation"]["status"], "unverified")
        self.record["artifact_id"] = 8
        self.record.update(status.evidence_template(self.snapshot(get)), host_follow_up=self.record["review"])
        self.assertEqual(self.stages(get)["host_follow_up"]["status"], "recorded")
        release["updated_at"] = "changed"
        self.assertEqual(self.stages(get)["host_follow_up"]["status"], "stale")
        reports["REAL-CLIENT.json"]["runs"][0]["passed"] = False
        self.assertEqual(self.stages(get)["host_smoke"]["status"], "failed")
        installed["host_sha256"] = "d" * 64
        self.assertEqual(self.stages(get)["host_validation"]["status"], "failed")
        asset = next(a for a in release["assets"] if a["name"] == "SHA256SUMS")
        asset["digest"] = "sha256:" + "d" * 64
        self.assertEqual(self.stages(get)["host_publication"]["status"], "unverified")
        self.host[2][2:] = [dict(id="host_signing", status="expired", next="Inspect expiry.")]
        self.assertEqual(self.stages(get)["host_validation"]["status"], "unverified")

    def publication(self, names):
        assets = [dict(name=name, state="uploaded", size=100, id=i, digest="sha256:" + self.record["sha256sums"])
                  for i, name in enumerate(sorted(names))]
        return dict(tag_name="v" + self.version, id=1, draft=False, prerelease=False, assets=assets,
                    updated_at="2026-12-26", published_at="2026-12-26")

    def test_nightjar_follow_up_distinguishes_a_draft_apple_and_play(self):
        self.client.update(tagged=True, follow_up=[dict(id="nightjar_play", status="external", next="Consult Play.")])
        nj = status.release_nightjar
        release = self.publication(nj.published_files(self.version) | nj.apple_files(self.version))
        get = lambda *_: release
        stages = self.stages(get)
        self.assertEqual(stages["nightjar_publication"]["status"], "passed")
        self.assertEqual(stages["nightjar_apple"]["status"], "passed")
        self.assertEqual(stages["nightjar_play"]["status"], "external")
        next(a for a in release["assets"] if a["name"].endswith(".dmg"))["size"] = 0
        self.assertEqual(self.stages(get)["nightjar_apple"]["status"], "missing")
        next(a for a in release["assets"] if a["name"] == "nightjar.apk")["state"] = "starter"
        self.assertEqual(self.stages(get)["nightjar_publication"]["status"], "missing")
        release["draft"] = True
        self.assertEqual(self.stages(get)["nightjar_publication"]["status"], "unverified")

    def test_only_a_complete_range_can_be_audited(self):
        # Preparation imports helpers from the checkout, which may leave bytecode behind.
        self.root = shutil.copytree(self.root, self.path.parent / "repo")
        self.assertEqual(prep.audit_base(self.root, "v1.0.0", self.head, {self.head}), self.base)
        self.assertIsNone(prep.audit_base(self.root, "v1.0.0", self.head, set()))
        self.assertIsNone(prep.audit_base(self.root, "v0.0.1", self.head, {self.head}))
        prep.run_release_prep(root=self.root, version=self.version, manifest_path=self.path, audit_only=True,
                              prev_tag_override="v0.0.1", pr_fetcher=lambda *_: (True, [], None), gate_runner=lambda _: [])
        self.assertNotIn("audited_sha", json.loads(self.path.read_text()))
        self.assertEqual(status.candidate(self.root, self.version, self.base, True)["status"], "stale")

    def test_hardware_report_must_still_match_the_tested_host(self):
        for obj, key, new in [(self.validation, "host_sha256", "d" * 64), (self.validation, "version", "1.2.3"),
                              (self.validation, "profile", "fast"), (self.validation["end_to_end"], "streams", []),
                              (self.validation["end_to_end"], "protocol_checks", {}),
                              (self.validation["end_to_end"]["streams"][0], "passed", False),
                              (self.validation["end_to_end"]["streams"][0], "audio_continuous", 0),
                              (self.validation["end_to_end"]["streams"][0], "motion_coverage", 0.9),
                              (self.validation["end_to_end"]["streams"][0], "codec", "other")]:
            old, obj[key] = obj[key], new
            check = next(c for c in self.snapshot()["checks"] if c["id"] == "hardware")
            self.assertIn(check["status"], ("stale", "unverified"))
            obj[key] = old

    def test_split_release_preserves_the_existing_tag(self):
        self.host = (True, "43276e464ae7955f6f0516dd291d23889002e1ae", self.host[2])
        result = self.snapshot()
        self.assertEqual(result["status"], "split")
        self.assertNotEqual(result["host_sha"], result["candidate_sha"])
        self.assertEqual(result["client_tree"], self.tree)
        self.assertEqual(result["mirror_sha"], self.client["mirror_sha"])
        self.client["tagged"] = True
        self.assertEqual(self.snapshot()["status"], "tagged")

    def test_failed_local_smoke_takes_priority_over_an_old_published_report(self):
        local = dict(self.validation, real_client={"passed": False})
        self.report.with_name("VALIDATION-LOCAL.json").write_text(json.dumps(local), encoding="utf-8")
        hardware = next(c for c in self.snapshot()["checks"] if c["id"] == "hardware")
        self.assertEqual(hardware["status"], "failed")


if __name__ == "__main__":
    unittest.main()
