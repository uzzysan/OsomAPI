# OsomAPI development release (PR 23)

**Target** is https://osomapi.uzzy.cloud/admin. The host can serve a placeholder.
A successful HTTP request alone does not establish a deployment.

## Plan and handoff, 2026-12-16

1. Done. Check PR head and freeze dependencies. Baseline 3684afe passed 106 Rust and
   12 Node tests on Windows. The first Ubuntu run failed on Windows-only process APIs.
2. Done. Exclude the interpreter runner at compile time on non-Windows and with
   `--features hosted`. Nonblank scripts fail both configuration validation and direct
   mapping of a saved snapshot. Blank mappings keep their previous behavior.
   Windows desktop tests cover the original trusted local mode. Python isolated mode
   is not a security boundary. Do not copy a desktop binary to the server.
3. Done locally. Hosted service passed 15 tests, one remote database case skipped.
   Loopback returned 401 without auth, 400 with a script and the field name,
   200 with a blank script. Five separate promotion tests include a simulated
   failed activation and rollback. Host commands in that test are stubs.
4. Pending until the checks on the actual revision pass. GitGuardian flagged a
   historical admin.js commit and Codacy requires action. Investigate with the
   owners, rotate a real credential if found and rerun checks. No bypass, dismissal
   or history change is part of this release.
5. Pending operator review. Confirm proxy isolation, state backup and host adapter,
   approve exactly one SHA and digest, verify externally, then remove approval.
   No server setup or activation is implied by these files.

## Build and trust boundary

A push to `feat/admin-console` runs the [workflow](../../.github/workflows/osom-dev.yml)
on GitHub-hosted runners. The token can only read repository contents. No deploy
credentials, repository secret references or self-hosted runners are needed.
Linux and Windows tests precede a Linux x86-64 release build, SQLite tests and
loopback checks. The public artifact contains one executable and expires in seven
days. Treat it as untrusted until reviewed. A passing build alone cannot deploy.

The operator runs a **separately reviewed copy** of `promote.py` from a trusted
directory with Python 3.11+, GitHub CLI signed in with read access, and OpenSSH.
Do not run commands supplied by the candidate with access to release credentials.
The script is intentionally bound to PR 23, its source repository, push branch,
workflow ID and the GitHub App IDs of the checks. A replacement workflow needs
independent review. Missing, ambiguous, failed and pending checks block transfer.
The script verifies the archive digest and reads one bounded ELF entry in memory.
Compare the executable SHA-256 with the reviewed run summary. A checksum protects
integrity, not the behavior of the program.

```sh
python3 -I -B promote.py "$COMMIT" "$RUN_ID"
# Only after independent review and host authorization
python3 -I -B promote.py "$COMMIT" "$RUN_ID" --approved-sha256 "$DIGEST" --deploy
```

## Server contract for infrastructure review

- Keep a deny-by-default HTTPS gateway in front of **every** path including assets,
  health, API and ingestion. Require a private network or an authenticated identity
  aware proxy. Preserve the service Authorization header. Avoid logging tokens or
  request bodies. Probe from outside without credentials and require denial or the
  identity provider before routing traffic. The service itself serves public HTML.
- Use only synthetic data and a new private SQLite state directory. Set
  `OSOM_HOST=127.0.0.1`, `OSOM_PORT=18198`, absolute `OSOM_STATE_DB` and an independent
  random `OSOM_ADMIN_TOKEN` of at least 32 bytes via a server-only protected
  environment file. Do not reuse deployment credentials or production secrets.
  Use a separate unprivileged runtime account, no host mounts or container socket,
  read-only filesystem except isolated data, no outbound access to other services,
  metadata or the Internet. Enforce network isolation outside the application.
  Admin-configured destinations, provider URLs and environment lookups are trusted
  features. Keep the route closed if these controls cannot be enforced.
- The example adapter assumes a pre-provisioned, sandboxed system unit
  `osom-dev.service` running `/var/lib/osom-dev-release/osom-service` with its working
  directory outside that tree. Use SIGINT for graceful shutdown. The release account
  owns the staging directory and can only restart/stop this unit through the host's
  service policy. Runtime can traverse and execute but cannot write there.
  Do not grant sudo, shell access, Docker access or a generic service management role.
- Provision the SSH alias `osom-dev-release` on the operator workstation with a
  dedicated identity and independently verified host key. Restrict its server key
  to a forced command running a reviewed root-owned copy of `receive.sh`, no
  forwarding or PTY. Install the reviewed `activate.sh` as root-owned
  `/usr/local/libexec/osom-dev-activate` only if this systemd contract matches the
  actual host. Neither script runs as root. No automatic installation.
- Before promotion, isolate the proxy, drain writes, back up SQLite consistently
  including any outstanding WAL state and verify restoration. Record previous
  binary digest. Ops alone sets root-owned `/etc/osom-dev/approved` to the exact
  lowercase commit and binary digest separated by one space. Remove it immediately
  after the attempt. The receiver locks, bounds and verifies the stream. The
  adapter preserves the previous executable and replaces it on the same filesystem.
- Check authenticated panel and synthetic mapping, unauthenticated denial,
  script rejection, retention, and outbound isolation before opening the gate.
  Failed local readiness or auth restores the previous executable or stops a
  first launch. On transport timeout, inspect the host before retrying. On external
  failure close the route, stop the unit and restore the known-good binary and
  matching state backup. Binary rollback alone does not reverse data changes.

References: [GitHub Actions security](https://docs.github.com/en/actions/reference/security/secure-use),
[artifact API](https://docs.github.com/en/rest/actions/artifacts),
[Python isolated mode](https://docs.python.org/3/using/cmdline.html#cmdoption-I).
