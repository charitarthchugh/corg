#!/usr/bin/env bash
# Checks that a Corg image starts, and that its data survives a restart and a
# replaced container. Given the folder scripts/download-photo-models.sh
# filled, it also checks that the image can read a photo, which shows that it
# includes ONNX Runtime.
# Usage: scripts/test-image.sh IMAGE [PHOTO_MODELS]
set -euo pipefail

image=$1
photo_models=${2:-}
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

if [[ -n $photo_models ]]; then
  samples=$(cd "$(dirname "$0")/../tests/samples/costco" && pwd)
  read=$(docker run --rm --user 0 \
    --volume "$(cd "$photo_models" && pwd):/models:ro" --volume "$samples:/samples:ro" \
    --env CORG_PHOTO_MODELS=/models "$image" corg read-photo /samples/warehouse_receipt_photo.jpg)
  if ! grep --quiet --fixed-strings 72.41 <<<"$read"; then
    echo "expected the image to read the total 72.41 from the sample photo but got:" >&2
    echo "$read" >&2
    exit 1
  fi
fi

echo "The image works and keeps its data."
