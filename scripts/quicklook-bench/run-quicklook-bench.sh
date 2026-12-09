#!/usr/bin/env bash
# Compare Quick Look markdown previewers (Kern vs QLMarkdown) by time-to-pixels.
#
# Usage: scripts/quicklook-bench/run-quicklook-bench.sh <out-dir> [rounds]
#
# - Builds quicklook-bench, makes a corpus from test-fixtures with remote images stripped
#   (no network in either previewer), and gives every sample its own file copy.
# - Alternates which previewer goes first each round to cancel out drift in system load.
# - Switches the active previewer with `pluginkit -e use/ignore` and restores both extensions'
#   elections exactly as they were on exit (even on Ctrl-C).
# - Needs Screen Recording permission for the terminal. The Quick Look panel takes focus while
#   it runs.
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="$(cd "$HERE/../.." && pwd)"
OUT="${1:?usage: run-quicklook-bench.sh <out-dir> [rounds]}"
ROUNDS="${2:-5}"
KERN_ID="com.gradigit.kern.quicklook"
QLM_ID="org.sbarex.QLMarkdown.QLExtension"
# Optional "floor" previewer: a do-nothing extension used to measure the system's cold-start floor.
FLOOR_ID="com.gradigit.kern.qlfloor.preview"
# Override with QL_BENCH_FIXTURES="a b c" (names of test-fixtures/*.md without extension).
read -r -a FIXTURES <<< "${QL_BENCH_FIXTURES:-native-editor-smoke readme-showcase stress-test cross-editor-benchmark ultimate-stress-test mega-stress-test}"

# Only write into a new or empty directory: every file below is then created by this run, so
# nothing that already existed can be overwritten (a wrong argument such as ~ or / is refused).
if [ -e "$OUT" ] && [ -n "$(ls -A "$OUT" 2>/dev/null)" ]; then
  echo "ERROR: output directory must be new or empty: $OUT" >&2
  exit 2
fi
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
CORPUS="$OUT/corpus"
BIN="$OUT/quicklook-bench"

# Record each extension's election (+ use, - ignore, blank default) so exit restores it exactly.
election_of() {
  case "$(pluginkit -m -i "$1" 2>/dev/null | head -1 | cut -c1)" in
    +) echo use ;;
    -) echo ignore ;;
    *) echo default ;;
  esac
}
KERN_BEFORE="$(election_of "$KERN_ID")"
QLM_BEFORE="$(election_of "$QLM_ID")"
FLOOR_BEFORE="$(election_of "$FLOOR_ID")"
restore() {
  local rc=$?
  pluginkit -e "$KERN_BEFORE" -i "$KERN_ID" >/dev/null 2>&1 || true
  pluginkit -e "$QLM_BEFORE" -i "$QLM_ID" >/dev/null 2>&1 || true
  pluginkit -e "$FLOOR_BEFORE" -i "$FLOOR_ID" >/dev/null 2>&1 || true
  echo "▸ restored Quick Look elections: kern=$KERN_BEFORE qlmarkdown=$QLM_BEFORE floor=$FLOOR_BEFORE"
  exit "$rc"
}
trap restore EXIT

echo "▸ building quicklook-bench"
swiftc -O -swift-version 5 "$HERE/QuickLookBench.swift" -o "$BIN"

echo "▸ building corpus (remote images stripped)"
mkdir -p "$CORPUS"
ditto "$REPO/test-fixtures" "$CORPUS/base"
for f in "${FIXTURES[@]}"; do
  # Edit this run's own copy in place (it was just created by ditto above).
  sed -E -i '' 's/!\[[^]]*\]\(https?:[^)]*\)//g' "$CORPUS/base/$f.md"
done
printf '.\n' >> "$CORPUS/park.txt"   # new file in the fresh output directory
cp "$CORPUS/base/native-editor-smoke.md" "$CORPUS/base/zz-warmup.md"

elect() {
  local target
  case "$1" in
    kern) target="$KERN_ID" ;;
    qlmarkdown) target="$QLM_ID" ;;
    floor) target="$FLOOR_ID" ;;
    *) echo "unknown previewer: $1" >&2; exit 2 ;;
  esac
  for id in "$KERN_ID" "$QLM_ID" "$FLOOR_ID"; do
    if [ "$id" != "$target" ]; then pluginkit -e ignore -i "$id" >/dev/null 2>&1 || true; fi
  done
  pluginkit -e use -i "$target"
  sleep 1
}

mkdir -p "$OUT/frames"   # final frame per sample (grayscale PNG) for eyeballing results
SAMPLES="$OUT/samples.jsonl"   # created by the first append below
for r in $(seq 1 "$ROUNDS"); do
  if [ $((r % 2)) -eq 1 ]; then ORDER=(kern qlmarkdown); else ORDER=(qlmarkdown kern); fi
  # QL_BENCH_PREVIEWERS="kern" runs a single previewer (before/after comparisons of Kern changes).
  if [ -n "${QL_BENCH_PREVIEWERS:-}" ]; then read -r -a ORDER <<< "$QL_BENCH_PREVIEWERS"; fi
  for p in "${ORDER[@]}"; do
    elect "$p"
    for mode in cold warm; do
      files=()
      for f in "${FIXTURES[@]}"; do
        copy="$CORPUS/base/$f.r$r.$p.$mode.md"
        cp "$CORPUS/base/$f.md" "$copy"
        files+=("$copy")
      done
      warm_args=()
      if [ "$mode" = warm ]; then warm_args=(--warmup "$CORPUS/base/zz-warmup.md"); fi
      echo "▸ round $r/$ROUNDS  $p  $mode"
      # ${arr[@]+...} form: macOS bash 3.2 treats an empty array as unbound under `set -u`.
      "$BIN" --label "$p" --park "$CORPUS/park.txt" --mode "$mode" ${warm_args[@]+"${warm_args[@]}"} \
        --timeout-ms 20000 --dump-dir "$OUT/frames" --out "$OUT/r$r-$p-$mode.jsonl" "${files[@]}"
      cat "$OUT/r$r-$p-$mode.jsonl" >> "$SAMPLES"
    done
  done
done

python3 "$HERE/summarize.py" "$SAMPLES" | tee -a "$OUT/summary.md"
python3 "$HERE/summarize.py" --phases "$SAMPLES" | tee -a "$OUT/summary.md"
