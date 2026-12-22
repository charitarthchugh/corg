#!/usr/bin/env bash
# Runs the tests on Postgres: starts a throwaway server, runs `cargo test`
# against it and stops it. Arguments are passed on to `cargo test`.
# Needs Docker.
#
# Each test creates its own database on the server and drops it when it
# ends. This counts the test databases before and after, and fails if any
# were left behind.
#
# CORG_TEST_POSTGRES_PORT       the local port to publish (default 5433)
# CORG_TEST_POSTGRES_CONTAINER  the container's name (default corg-test-postgres)
set -euo pipefail

cd "$(dirname "$0")/.."
port=${CORG_TEST_POSTGRES_PORT:-5433}
name=${CORG_TEST_POSTGRES_CONTAINER:-corg-test-postgres}

# The tests run many installations at once, each with its own connections:
# the defaults of 64 MB shared memory and 100 connections are too few.
docker run --detach --rm --name "$name" --shm-size=1g \
    --env POSTGRES_PASSWORD=corg --publish "127.0.0.1:$port:5432" \
    postgres:18-alpine -c max_connections=500 >/dev/null
# Nothing on it is kept, so it is killed, not shut down.
trap 'docker kill "$name" >/dev/null' EXIT

# Over TCP, because the server that only sets the database up listens on
# the socket alone.
tries=0
until docker exec "$name" pg_isready --quiet --host 127.0.0.1; do
    tries=$((tries + 1))
    if [ "$tries" -ge 120 ]; then
        echo "Postgres did not start" >&2
        exit 1
    fi
    sleep 0.5
done

test_databases() {
    docker exec "$name" psql --username postgres --tuples-only --no-align \
        --command "SELECT count(*) FROM pg_database WHERE datname LIKE 'corg_test_%'"
}

echo "Test databases before: $(test_databases)"
status=0
CORG_TEST_POSTGRES_URL="postgres://postgres:corg@localhost:$port/postgres" \
    cargo test --locked "$@" || status=$?
left=$(test_databases)
echo "Test databases after: $left"
if [ "$left" -ne 0 ]; then
    echo "The tests left $left databases behind" >&2
    status=1
fi
exit "$status"
