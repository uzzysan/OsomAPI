# OsomAPI development release

The target is https://osomapi.uzzy.cloud/admin. A 200 response with a placeholder
does not indicate a successful deployment. This workflow never merges PR 23.

## Plan and handoff, 2026-12-16

1. Done. Freeze dependencies and reproduce the Windows-only process API failure
   in Ubuntu CI. The original Windows baseline passed 106 Rust and 12 Node tests.
2. Done. Exclude the interpreter runner at compile time on non-Windows and with
   `--features hosted`. Hosted tests cover both configuration validation and direct
   mapping of saved snapshots. Blank mappings keep their previous behavior.
   The original trusted Windows desktop mode retains its own tests. Python
   isolated mode is not a security boundary. Do not copy a desktop binary to the host.
3. Verified locally. Hosted service passed 15 tests, one remote database case
   skipped. Loopback returned 401 without auth, 400 with a script and the field
   name, 200 with a blank script. In Actions the Linux workspace passed 102 Rust
   and 12 Node tests and Windows passed 8 library tests before Compose integration.
4. Verified on 3db1ecb. Actions tested Linux (102 workspace tests and 12 Node),
   Windows (8 library tests) and the release build (15 tests), built the image
   and ran its container checks. Publication stopped at failed GitGuardian and
   Codacy checks. No SSH job ran. The earlier file-transfer proposal was replaced
   by the [Compose workflow](../../.github/workflows/osom-dev.yml) and
   [image build](image.sh). Never install the superseded scripts.
5. Remaining gates. Verify the current run, resolve GitGuardian's historical
   admin.js finding and Codacy's review requirement with the owners. Rotate any
   genuine credential. No rule changes or history rewrites. Keep the route closed
   until the access checks and isolated deployment below are verified.

## Build and publication

Pushes to `feat/admin-console` run on ephemeral GitHub-hosted machines. No server
key is available to build jobs. After both test jobs, run release tests, build
the Linux amd64 executable, copy its exact dynamic dependencies into a scratch
image and smoke-test it with disposable SQLite storage. The seven-day artifact
contains the image tar only. Never include a state database, env file or keys.

The publication job has no checkout and requires a current open PR head,
the named GitHub App checks and successful commit statuses. Missing, failed,
pending or ambiguous required checks stop publication. Rerun after checks
complete. Publish the exact tested image to GHCR using only the ephemeral
GitHub token. The revision tag is for discovery. Use the immutable
`ghcr.io/uzzysan/osomapi-dev@sha256:…` from the publish summary for deployment.

## Before approving the environment

- Review the SHA, changes to this workflow and security reports. Verify the SSH
  host fingerprint independently. Keep the release key and pinned known-hosts
  entry in **environment** secrets `OSOM_DEPLOY_KEY` and `OSOM_KNOWN_HOSTS`.
  Restrict `osomapi-dev` to the PR branch and a required owner reviewer.
  Set environment variable `OSOM_DEPLOY_TARGET` to the dedicated user@host on
  port 22. The key must permit only the fixed Compose pull/up/status command,
  with forwarding, interactive shells and PTYs disabled. No remote arguments
  or files are sent. The workflow never receives runtime credentials.
- Configure a separate, read-only registry identity on the host if necessary.
  Save the previous Compose configuration and image digest. Drain writes,
  take a consistent SQLite backup including pending WAL state and verify
  restoration. Pin the new digest in server-side Compose, verify the resolved
  reference, then set the full matching `OSOM_APPROVED_IMAGE` environment variable
  and approve the job. The variable is an operator assertion. The restricted
  SSH interface cannot independently read the server's Compose file.
- Run as 65532:65532, read-only root, no capabilities, no privilege escalation,
  no host port, no container socket, no outbound access. Mount writable private
  storage only at `/data`. Default state is `/data/state.db`, internal HTTP port
  8080. Use a fresh random `OSOM_ADMIN_TOKEN` of at least 32 bytes from a protected
  host-only env file. No production secrets. Use only synthetic data. Admin
  destinations and environment lookups are trusted features. Keep the gateway
  on the isolated network and verify egress denial independently of Compose.
- Protect every path including ingestion, status, assets and admin. Require
  valid Authelia session and preserve the application Bearer token. The check
  accepts only a 302 to the HTTPS login root at auth.uzzy.cloud, without following
  redirects. Before opening, verify a real login and ensure requests that lack a
  session never reach the app. Check IPv4 and IPv6 if present. Do not log bodies,
  tokens, SSH output or redirect queries.

## Machine access

Keep the entire public hostname behind Authelia. A machine cannot use the public
API with just its application token. Until a separately authenticated private
gateway is provisioned there is no unattended client access. Do not reuse a
browser session or grant blanket exceptions. The proposed separate mutual TLS gateway
must verify the client, allow only POST to its configured endpoint names and GET
of a single job by ID, and preserve the endpoint Bearer token for the service's
own ownership checks. Deny administration, provider, event, retry and list routes.

## Verification and rollback

The deploy job rechecks the head, providers, digest assertion and anonymous
denial before its SSH step. It checks denial again after SSH. A successful
forced command alone cannot prove application readiness. Verify the live
container digest, internal /readyz, authenticated panel, blank mapping,
script rejection, anonymous denial and network isolation before acceptance.
On timeout inspect the host before retrying. On failure close the route,
stop writes, restore the previous pinned Compose configuration and matching
data backup, rerun the restricted command and repeat the probes.

References: [GitHub Actions security](https://docs.github.com/en/actions/reference/security/secure-use),
[environments](https://docs.github.com/en/actions/reference/workflows-and-actions/deployments-and-environments),
[Python isolated mode](https://docs.python.org/3/using/cmdline.html#cmdoption-I).
