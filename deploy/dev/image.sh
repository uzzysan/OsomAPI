#!/usr/bin/env bash
# Build the image only on an ephemeral runner without deploy credentials.
set -euo pipefail
binary=target/release/osom-service
rootfs="$RUNNER_TEMP/rootfs"
mkdir -p "$rootfs/data"
cp "$binary" "$rootfs/osom-service"
# Include the exact ELF loader and runtime libraries used by the Ubuntu build.
ldd "$binary" | awk '/=> \// {print $3} $1 ~ /^\// {print $1}' > "$RUNNER_TEMP/libraries"
while read -r library; do
    cp -L --parents "$library" "$rootfs"
done < "$RUNNER_TEMP/libraries"
image="ghcr.io/uzzysan/osomapi-dev:$GITHUB_SHA"
docker build --network none -t "$image" -f deploy/dev/Dockerfile "$rootfs"
token=$(openssl rand -hex 32)
export OSOM_ADMIN_TOKEN="$token"
container=$(docker run --detach --read-only --cap-drop ALL --security-opt no-new-privileges \
    --tmpfs /data:rw,noexec,nosuid,nodev,uid=65532,gid=65532,mode=0700 \
    -e OSOM_ADMIN_TOKEN -p 127.0.0.1:18198:8080 "$image")
trap 'docker rm -f "$container" >/dev/null' EXIT
curl -fsS --retry 8 --retry-all-errors --retry-delay 1 --max-time 5 \
    http://127.0.0.1:18198/readyz -o /dev/null
curl -fsS http://127.0.0.1:18198/admin -o /dev/null
test "$(curl -sS -o /dev/null -w '%{http_code}' http://127.0.0.1:18198/api/endpoints)" = 401
docker save "$image" -o "$RUNNER_TEMP/osom-image.tar"
sha256sum "$binary" "$RUNNER_TEMP/osom-image.tar" >> "$GITHUB_STEP_SUMMARY"
