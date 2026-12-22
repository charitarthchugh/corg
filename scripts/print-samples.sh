#!/usr/bin/env bash
# Prints the receipt and order samples in tests/samples/costco to PDF with
# headless Chromium, as a person would with the browser's print dialog.
# A receipt is printed the way "Print Receipt" does it: only the receipt
# inside the dialog. An order's details page is printed whole.
# Usage: scripts/print-samples.sh [chromium]
set -euo pipefail

chromium=${1:-chromium}
samples=$(cd "$(dirname "$0")/../tests/samples/costco" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

print() {
  "$chromium" --headless --disable-gpu --no-pdf-header-footer \
    --user-data-dir="$work/profile" --print-to-pdf="$2" "file://$1" 2>/dev/null
}

for page in "$samples"/warehouse_*receipt*.html; do
  name=$(basename "$page" .html)
  {
    echo '<!doctype html><html lang="en-US"><head><meta charset="utf-8"><title>print</title>'
    echo '<style>body { font-family: monospace; width: 3.5in; } td { padding: 0 0.5em; }</style></head><body>'
    sed -n '/<div id="dataToPrint">/,/automation-id="closePopup"/p' "$page" | sed '$d'
    echo '</body></html>'
  } > "$work/$name.html"
  print "$work/$name.html" "$samples/$name.pdf"
done

for page in "$samples"/online_order_delivered.html "$samples"/online_order_in_progress.html; do
  print "$page" "$samples/$(basename "$page" .html).pdf"
done
