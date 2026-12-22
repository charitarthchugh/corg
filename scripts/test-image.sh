#!/usr/bin/env bash
# Checks that a Corg image starts, and that its data survives a restart and a
# replaced container.
# Usage: scripts/test-image.sh IMAGE
set -euo pipefail

image=$1
name=corg-image-test-$$
person='{"name":"Robin","password":"correct horse battery"}'

cleanup() {
  docker rm --force "$name" >/dev/null 2>&1 || true
  docker volume rm "$name" >/dev/null 2>&1 || true
}
trap cleanup EXIT

run() {
  docker run --detach --name "$name" --volume "$name:/data" --publish 127.0.0.1::3000 "$image" >/dev/null
}

# request METHOD PATH: prints the response body, and fails on an error status.
request() {
  local address
  address=$(docker port "$name" 3000/tcp)
  curl --silent --show-error --fail --retry 20 --retry-delay 1 --retry-all-errors \
    --request "$1" --header 'Content-Type: application/json' "${@:3}" "http://$address$2"
}

expect() {
  if [[ $1 != "$2" ]]; then
    echo "expected $2 but got $1" >&2
    docker logs "$name" >&2
    exit 1
  fi
}

run
expect "$(request GET /api/setup)" '{"needed":true}'
expect "$(request POST /api/setup --data "$person")" '{"name":"Robin","role":"owner"}'

docker restart "$name" >/dev/null
expect "$(request POST /api/session --data "$person")" '{"name":"Robin","role":"owner"}'

docker rm --force "$name" >/dev/null
run
expect "$(request POST /api/session --data "$person")" '{"name":"Robin","role":"owner"}'

echo "The image works and keeps its data."
