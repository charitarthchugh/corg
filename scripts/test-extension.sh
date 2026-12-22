#!/usr/bin/env bash
# Runs the smoke test of the browser extension: it captures the sample
# Costco pages and saves them to a Corg built from this source. It never
# contacts costco.com. Needs Node.js 20 or newer.
set -euo pipefail

cd "$(dirname "$0")/.."
cargo build --locked
cd extension
npm ci --no-audit --no-fund
npm test
