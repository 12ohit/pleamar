#!/bin/sh
# The corpus of step 1 through the DOM layer, compared with Chromium's references.
#   run-corpus.sh            build the example, run the 25 cases, compare, print N/25 and the table
#   run-corpus.sh --regen    first make the references again with headless Chromium (Node >= 22)
# Env: CARGO_TARGET_DIR, OUT (default: a folder under $TMPDIR). Needs python3 with PIL + numpy.
set -e
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
CORPUS="$HERE/escalon-1"
OUT=${OUT:-${TMPDIR:-/tmp}/html-js-corpus}
rm -rf "$OUT"; mkdir -p "$OUT/ours" "$OUT/ref"
cd "$ROOT"
if [ "$1" = "--regen" ]; then
  node "$HERE/reference/run.mjs" "$CORPUS" "$OUT/ref"
  for d in "$OUT"/ref/*/; do n=$(basename "$d"); cp "$d/shot.png" "$CORPUS/$n/reference.png"; cp "$d/probe.txt" "$CORPUS/$n/reference-probe.txt"; done
fi
cargo build --features html-js --example html-js-dom
BIN=${CARGO_TARGET_DIR:-target}/debug/examples/html-js-dom
for d in "$CORPUS"/*/; do n=$(basename "$d"); timeout 60 "$BIN" "$d" "$OUT/ours/$n" >/dev/null 2>"$OUT/ours/$n.err" || echo "$n: crashed"; done
python3 "$HERE/compare.py" "$OUT/ours" "$CORPUS" "$OUT/report.md"
