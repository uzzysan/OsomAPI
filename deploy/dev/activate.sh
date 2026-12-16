#!/usr/bin/env bash
# Optional systemd adapter. Install only on a host provisioned to the runbook.
set -euo pipefail
umask 077
export PATH=/usr/bin:/bin
[[ $EUID -ne 0 && $1 =~ ^[0-9a-f]{40}$ && $2 =~ ^[0-9a-f]{64}$ ]]
cd /var/lib/osom-dev-release
[[ $(cat /etc/osom-dev/approved) == "$1 $2" ]]
staged=$(mktemp ./stage.XXXXXXXX)
trap 'rm -f -- "$staged"' EXIT
cat > "$staged"
printf '%s  %s\n' "$2" "$staged" | sha256sum --check --status
chmod 0755 "$staged"

probe() {
    local status
    curl -fsS --noproxy '*' --max-time 3 http://127.0.0.1:18198/readyz -o /dev/null || return 1
    status=$(curl -sS --noproxy '*' --max-time 3 -o /dev/null -w '%{http_code}' \
        http://127.0.0.1:18198/api/endpoints) || return 1
    [[ $status == 401 ]]
}

start_and_check() {
    systemctl --no-ask-password restart osom-dev.service || return 1
    for _ in {1..12}; do
        if systemctl is-active --quiet osom-dev.service && probe; then return 0; fi
        sleep 1
    done
    return 1
}

previous=''
if [[ -f osom-service ]]; then
    previous=$(mktemp ./previous.XXXXXXXX)
    cp -p -- osom-service "$previous"
fi
mv -fT -- "$staged" osom-service
if ! start_and_check; then
    if [[ -n $previous ]]; then
        cp -p -- "$previous" "$staged"
        mv -fT -- "$staged" osom-service
        start_and_check || systemctl --no-ask-password stop osom-dev.service
    else
        systemctl --no-ask-password stop osom-dev.service
        mv -T -- osom-service "$staged"
    fi
    exit 1
fi
printf 'Ready on loopback %s %s\n' "$1" "$2"
