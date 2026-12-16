"""Run from a reviewed operator copy. The PR supplies bytes, never commands."""

import argparse
import hashlib
import io
import json
import re
import subprocess
import zipfile

REPOSITORY = "uzzysan/OsomAPI"
BRANCH = "feat/admin-console"
REQUIRED_CHECKS = {
    (46505, "GitGuardian Security Checks"),
    (56611, "Codacy Static Code Analysis"),
    (15368, "Test workspace and admin"),
    (15368, "Test local Python on Windows"),
    (15368, "Build hosted service"),
}
SIZE_LIMIT = 128 * 1024 * 1024


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def download(path):
    return subprocess.run(
        ["gh", "api", "--hostname", "github.com", f"repos/{REPOSITORY}/{path}"],
        check=True, stdout=subprocess.PIPE, timeout=90,
    ).stdout


def metadata(path):
    return json.loads(download(path))


def verify_checks(commit, report):
    checks = report["check_runs"]
    require(len(checks) == report["total_count"], "Incomplete check list")
    observed = set()
    for check in checks:
        identity = (check["app"]["id"], check["name"])
        require(check["head_sha"] == commit, "Check SHA mismatch")
        require(check["status"] == "completed" and check["conclusion"] == "success",
                f"Check not green: {identity!r}")
        require(identity not in observed, "Ambiguous check identity")
        observed.add(identity)
    require(REQUIRED_CHECKS <= observed, "Required checks missing")


def verify_head(commit):
    pull = metadata("pulls/23")
    require(pull["state"] == "open" and not pull["draft"]
            and pull["head"]["repo"]["full_name"] == REPOSITORY
            and pull["head"]["ref"] == BRANCH and pull["head"]["sha"] == commit
            and pull["base"]["ref"] == "main", "PR changed or not ready")
    verify_checks(commit, metadata(f"commits/{commit}/check-runs?per_page=100"))
    statuses = metadata(f"commits/{commit}/status")
    require(not statuses["total_count"] or statuses["state"] == "success",
            "Commit statuses not green")


def select_artifact(commit, run_id, run, listing):
    require(run["id"] == run_id and run["workflow_id"] == 456955139
            and run["event"] == "push" and run["path"] == ".github/workflows/osom-dev.yml"
            and run["head_repository"]["full_name"] == REPOSITORY
            and run["head_branch"] == BRANCH and run["head_sha"] == commit
            and run["status"] == "completed" and run["conclusion"] == "success",
            "Unexpected or unsuccessful workflow")
    require(listing["total_count"] == len(listing["artifacts"]) == 1,
            "Expected one artifact")
    artifact = listing["artifacts"][0]
    require(not artifact["expired"] and artifact["name"] == f"osom-dev-{commit}"
            and artifact["workflow_run"]["id"] == run_id
            and artifact["workflow_run"]["head_sha"] == commit
            and 0 < artifact["size_in_bytes"] <= SIZE_LIMIT, "Unexpected artifact")
    return artifact


def unpack(archive, digest):
    require("sha256:" + hashlib.sha256(archive).hexdigest() == digest,
            "Archive digest mismatch")
    with zipfile.ZipFile(io.BytesIO(archive)) as bundle:
        require(bundle.namelist() == ["osom-service"], "Unexpected archive entries")
        require(0 < bundle.infolist()[0].file_size <= SIZE_LIMIT, "Invalid binary size")
        executable = bundle.read("osom-service")
    require(executable.startswith(b"\x7fELF\x02\x01") and executable[18:20] == b"\x3e\x00",
            "Expected x86-64 ELF")
    return executable


def candidate(commit, run_id):
    verify_head(commit)
    path = f"actions/runs/{run_id}"
    artifact = select_artifact(commit, run_id, metadata(path), metadata(path + "/artifacts"))
    archive = download(f"actions/artifacts/{int(artifact['id'])}/zip")
    return unpack(archive, artifact["digest"])


def promote(commit, run_id, approved_digest, deploy):
    require(re.fullmatch("[0-9a-f]{40}", commit) and run_id > 0, "Invalid revision")
    executable = candidate(commit, run_id)
    digest = hashlib.sha256(executable).hexdigest()
    if not deploy:
        print(f"Verified {commit} binary sha256 {digest}. No transfer.")
        return
    require(digest == approved_digest, "Expected the reviewed binary SHA-256")
    verify_head(commit)
    subprocess.run(
        ["ssh", "-T", "-a", "-x", "-oBatchMode=yes", "-oStrictHostKeyChecking=yes",
         "-oClearAllForwardings=yes", "osom-dev-release",
         "osom-dev-install", commit, digest],
        input=executable, timeout=180, check=True,
    )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("commit")
    parser.add_argument("run_id", type=int)
    parser.add_argument("--approved-sha256")
    parser.add_argument("--deploy", action="store_true")
    options = parser.parse_args()
    try:
        promote(options.commit, options.run_id, options.approved_sha256, options.deploy)
    except (ValueError, KeyError, OSError, subprocess.SubprocessError, zipfile.BadZipFile) as error:
        raise SystemExit(f"Promotion stopped: {error}") from None
