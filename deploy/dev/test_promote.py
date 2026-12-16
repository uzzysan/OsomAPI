import hashlib
import io
import unittest
import zipfile
from unittest.mock import patch

import promote

COMMIT = "a" * 40
BINARY = b"\x7fELF\x02\x01" + bytes(12) + b"\x3e\x00"
DIGEST = hashlib.sha256(BINARY).hexdigest()


def check_report():
    checks = [
        {"app": {"id": app_id}, "name": name, "head_sha": COMMIT,
         "status": "completed", "conclusion": "success"}
        for app_id, name in promote.REQUIRED_CHECKS
    ]
    return {"check_runs": checks, "total_count": len(checks)}


class PromotionTests(unittest.TestCase):
    def test_require_complete_green_provider_checks(self):
        promote.verify_checks(COMMIT, check_report())
        for field, value in [("conclusion", "failure"), ("conclusion", "action_required"),
                             ("status", "queued"), ("head_sha", "b" * 40), ("app", {"id": 0})]:
            with self.subTest(field=field, value=value):
                report = check_report()
                report["check_runs"][0][field] = value
                with self.assertRaises(ValueError):
                    promote.verify_checks(COMMIT, report)
        report = check_report()
        report["check_runs"].pop()
        with self.assertRaises(ValueError):
            promote.verify_checks(COMMIT, report)

    def test_require_exact_push_and_unexpired_artifact(self):
        run = dict(id=1, workflow_id=456955139, event="push", head_sha=COMMIT,
                   path=".github/workflows/osom-dev.yml", head_branch=promote.BRANCH,
                   head_repository={"full_name": promote.REPOSITORY},
                   status="completed", conclusion="success")
        artifact = dict(name=f"osom-dev-{COMMIT}", workflow_run=run, expired=False,
                        size_in_bytes=100)
        listing = {"total_count": 1, "artifacts": [artifact]}
        self.assertIs(promote.select_artifact(COMMIT, 1, run, listing), artifact)
        for override in [dict(event="pull_request"), dict(head_branch="other"),
                         dict(head_repository={"full_name": "fork/repo"}), dict(workflow_id=0)]:
            with self.assertRaises(ValueError):
                promote.select_artifact(COMMIT, 1, run | override, listing)
        artifact["expired"] = True
        with self.assertRaises(ValueError):
            promote.select_artifact(COMMIT, 1, run, listing)

    def test_archive_digest_and_exact_entry(self):
        for name in ["osom-service", "../osom-service"]:
            buffer = io.BytesIO()
            with zipfile.ZipFile(buffer, "w") as archive:
                archive.writestr(name, BINARY)
            payload = buffer.getvalue()
            digest = "sha256:" + hashlib.sha256(payload).hexdigest()
            with self.assertRaises(ValueError):
                promote.unpack(payload, "bad digest")
            if name == "osom-service":
                self.assertEqual(promote.unpack(payload, digest), BINARY)
            else:
                with self.assertRaises(ValueError):
                    promote.unpack(payload, digest)

    @patch("promote.subprocess.run")
    @patch("promote.candidate", return_value=BINARY)
    @patch("promote.verify_head")
    def test_transport_requires_explicit_deploy_digest_and_recheck(self, verify, candidate, send):
        promote.promote(COMMIT, 1, None, False)
        with self.assertRaises(ValueError):
            promote.promote(COMMIT, 1, "other", True)
        verify.side_effect = ValueError("head changed")
        with self.assertRaises(ValueError):
            promote.promote(COMMIT, 1, DIGEST, True)
        send.assert_not_called()
        verify.side_effect = None
        promote.promote(COMMIT, 1, DIGEST, True)
        send.assert_called_once()
        self.assertEqual(send.call_args.kwargs["input"], BINARY)
        self.assertEqual(send.call_args.args[0][-2:], [COMMIT, DIGEST])
