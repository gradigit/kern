#!/usr/bin/env bash
# Bounded mutation run over the inline/decoration core.
#
# Usage:
#   ./scripts/mutants.sh                       # cache.rs, whole file (18 cache mutants)
#   ./scripts/mutants.sh decoration.rs 1/8     # decoration.rs, shard 1 of 8
#   ./scripts/mutants.sh inline.rs 2/8         # inline.rs, shard 2 of 8
#
# The file must be one of the three scoped in windows/mutants.toml. One file
# and one shard per invocation bound the run: the whole scope has ~580 mutants
# and a full run is not meant to be a local gate.
#
# Runs in place by default. kern-core's existing tests read repo-level
# fixtures under test-fixtures/, which a copied build tree does not contain,
# so cargo-mutants' baseline only passes in this checkout. In-place mode
# restores the mutated file after each mutant, but it modifies the source tree
# while it runs: do not edit or test the same tree concurrently. Set
# MUTANTS_IN_PLACE=0 to use a copied tree (needs a self-contained test suite).
#
# Environment:
#   MUTANTS_IN_PLACE 1 (default) runs in place; 0 copies the tree
#   MUTANTS_JOBS     job count for copy mode (2)
#   MUTANTS_TIMEOUT  per-mutant timeout in seconds (120)
#
# Requires cargo-mutants:
#   cargo install --locked cargo-mutants
#
# The mutants.out report stays under .swarm/scratch/KU-win-010/mutants/.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo="$(cd "$root/.." && pwd)"
scratch="$repo/.swarm/scratch/KU-win-010/mutants"

file="${1:-cache.rs}"
shard="${2:-}"
in_place="${MUTANTS_IN_PLACE:-1}"
jobs="${MUTANTS_JOBS:-2}"
timeout="${MUTANTS_TIMEOUT:-120}"

case "$file" in
  inline.rs | cache.rs | decoration.rs) ;;
  *)
    echo "file must be one of: inline.rs cache.rs decoration.rs" >&2
    exit 2
    ;;
esac

if ! command -v cargo-mutants >/dev/null 2>&1; then
  echo "cargo-mutants is not installed; install it with:" >&2
  echo "  cargo install --locked cargo-mutants" >&2
  exit 127
fi

mkdir -p "$scratch/tmp" "$scratch/out"
cd "$root"

# Mutant names start with their file path, so --re narrows the scoped config
# to one file without dropping the rest of mutants.toml.
#
# cargo-mutants v27 quirk: struct-literal field mutants bypass the --re name
# filter, so a "cache.rs" run also tests a couple of `Claim` field mutants from
# decoration.rs. Read the score per file from the output, not from the shard
# label.
escaped="${file//./\\.}"
args=(
  --config mutants.toml
  --re "^crates/kern-core/src/${escaped}:"
  --timeout "$timeout"
  --output "$scratch/out"
)
if [ -n "$shard" ]; then
  args+=(--shard "$shard")
fi
if [ "$in_place" = "1" ]; then
  # --in-place is incompatible with --jobs.
  args+=(--in-place)
else
  args+=(--jobs "$jobs")
fi

child=""
on_signal() {
  local code="$1"
  trap - INT TERM HUP
  if [ -n "$child" ] && kill -0 "$child" 2>/dev/null; then
    kill -TERM "$child" 2>/dev/null || true
    wait "$child" 2>/dev/null || true
  fi
  # In-place mode restores after each mutant; an abrupt stop can still leave
  # one behind. Never restore with git (that could discard real work) - warn.
  if grep -rq "changed by cargo-mutants" "$root/crates" 2>/dev/null; then
    echo "WARNING: interrupted run may have left a mutation behind." >&2
    echo "Review: git -C \"$repo\" diff -- windows/crates" >&2
  fi
  exit "$code"
}
trap 'on_signal 130' INT
trap 'on_signal 143' TERM
trap 'on_signal 129' HUP

TMPDIR="$scratch/tmp" cargo mutants "${args[@]}" &
child=$!
status=0
wait "$child" || status=$?
exit "$status"
