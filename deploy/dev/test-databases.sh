#!/usr/bin/env bash
# Disposable databases for the native-type regression on a fresh Actions runner.
set -euo pipefail

postgres_container=''
mysql_container=''
cleanup() {
  if [[ -n "$mysql_container" ]]; then docker stop "$mysql_container" >/dev/null; fi
  if [[ -n "$postgres_container" ]]; then docker stop "$postgres_container" >/dev/null; fi
}
trap cleanup EXIT

OSOM_TEST_DB_PASSWORD=$(openssl rand -hex 32)
echo "::add-mask::$OSOM_TEST_DB_PASSWORD"
export OSOM_TEST_DB_PASSWORD
export POSTGRES_PASSWORD="$OSOM_TEST_DB_PASSWORD" MYSQL_ROOT_PASSWORD="$OSOM_TEST_DB_PASSWORD"

# Docker Hub rate-limits pulls by IP and hosted runners share addresses, so a
# pull can come back as a 429 or a spurious "unauthorized". Retry with a pause
# before treating it as a real failure; the images are pinned by digest, so a
# retry can never fetch different content.
run_container() {
  local attempt
  for attempt in 1 2 3 4 5; do
    if output=$(docker run --rm -d "$@" 2>&1); then
      printf '%s' "$output"
      return 0
    fi
    echo "docker run failed (attempt ${attempt}/5): ${output}" >&2
    sleep $((attempt * 10))
  done
  return 1
}

# PostgreSQL 16 and MySQL 8.4. TCP becomes available after initial database setup.
postgres_container=$(run_container -p 127.0.0.1:15432:5432 \
  -e POSTGRES_PASSWORD -e POSTGRES_DB=osom_test \
  postgres@sha256:a58e0deb74f7f4e9241cabc21dc18b9ba9d1e6d311fe099edbfd52fc8692c811)
mysql_container=$(run_container -p 127.0.0.1:13306:3306 \
  -e MYSQL_ROOT_PASSWORD -e MYSQL_DATABASE=osom_test -e MYSQL_ROOT_HOST=% \
  mysql@sha256:2eefa37102820b382a2655dd5f0d3c237dc9e7101881cf8606f0552b134676ac)
unset POSTGRES_PASSWORD MYSQL_ROOT_PASSWORD

deadline=$((SECONDS + 120))
until docker exec "$postgres_container" pg_isready -h 127.0.0.1 -U postgres -d osom_test -q &&
      docker exec "$mysql_container" mysqladmin --protocol=tcp -h 127.0.0.1 ping --silent; do
  if (( SECONDS >= deadline )); then
    echo 'Timed out waiting for disposable databases' >&2
    exit 1
  fi
  sleep 2
done

cargo +1.99.0 test --locked -p osom-service --test service \
  remote_database_destinations_store_native_types -- --ignored --exact
