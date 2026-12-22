#!/usr/bin/env bash
# Runs every check that needs no Docker image. CI runs this same script.
#
#   scripts/check.sh             format, lints, the glossary check, the tests
#                                on SQLite and the extension's smoke test
#   scripts/check.sh --fast      format, lints and the glossary check only,
#                                as the pre-commit hook does
#   scripts/check.sh --postgres  everything, and the tests on Postgres too
#                                (needs Docker)
#
# The extension's smoke test needs Node.js 20 or newer. The photo reader's
# own tests and the Docker image are not checked here: see README.md.
set -euo pipefail

cd "$(dirname "$0")/.."
fast=false
postgres=false
for argument in "$@"; do
    case "$argument" in
        --fast) fast=true ;;
        --postgres) postgres=true ;;
        *)
            echo "usage: scripts/check.sh [--fast | --postgres]" >&2
            exit 2
            ;;
    esac
done

step() {
    printf '\n== %s\n' "$*"
    "$@"
}

step cargo fmt --check
step cargo clippy --all-targets --locked -- -D warnings
step scripts/check-glossary.pl
if "$fast"; then
    exit 0
fi
step cargo test --locked
step scripts/test-extension.sh
if "$postgres"; then
    step scripts/test-postgres.sh
fi
printf '\nAll checks passed\n'
