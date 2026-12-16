#!/usr/bin/env bash
# Forced SSH command for a dedicated, unprivileged release account.
set -euo pipefail
umask 077
export PATH=/usr/bin:/bin
[[ $EUID -ne 0 ]]
[[ ${SSH_ORIGINAL_COMMAND:-} =~ ^osom-dev-install\ ([0-9a-f]{40})\ ([0-9a-f]{64})$ ]] || exit 64
commit=${BASH_REMATCH[1]}
digest=${BASH_REMATCH[2]}
cd /var/lib/osom-dev-release
exec 9>.lock
flock -n 9
# Ops writes this file separately, after reviewing the candidate and the host policy.
[[ $(cat /etc/osom-dev/approved) == "$commit $digest" ]] || exit 65
candidate=$(mktemp ./candidate.XXXXXXXX)
trap 'rm -f -- "$candidate"' EXIT
head -c 134217729 > "$candidate"
[[ -s $candidate && $(stat -c %s "$candidate") -le 134217728 ]]
printf '%s  %s\n' "$digest" "$candidate" | sha256sum --check --status
[[ $(cat /etc/osom-dev/approved) == "$commit $digest" ]] || exit 65
# Host-specific adapter owns staging, readiness checks and rollback. Never run the payload here.
exec_path=/usr/local/libexec/osom-dev-activate
[[ -x $exec_path ]] || exit 69
"$exec_path" "$commit" "$digest" < "$candidate"
