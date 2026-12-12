# KU-win-040 adversarial review

Role: adversarial reviewer (subagent), read-only on the repository.
Tree: `~/Projects/kern` at `08a524e` plus the uncommitted KU-win-040 changes
(`windows/crates/kern-core/src/block_index.rs`, `kern-core/tests/incremental_blocks.rs`,
`kern-layout/src/engine.rs`, `kern-layout/tests/incremental.rs`).
Date: 2026-12-12.
Scope: the reparse-bounded layout audit - `BlockIndex::last_reparse_range` and
`LayoutEngine::bounded_sync` - and the claim that a bounded audit cannot miss a changed block.

Method: read `bounded_sync`, `apply_edit`, the scanner's convergence rules (`convergeable`,
`ResumeState`, `checkpoint_matches`) and the definition/reveal handling; then built an
independent probe against this exact tree under `.swarm/scratch/KU-win-040/verify/` (a copy of
the KU-win-039 verifier probe with new modes: a reparse-contract battery, a layout
differential over that battery, and a bounded-path-only fuzz). Every failing seed was re-run
on `git archive` snapshots of `7e6f56c` (pre-039) and `08a524e` (HEAD, post-039) to separate
pre-existing failures from regressions.

Severity legend: S1 blocker/data loss · S2 major · S3 moderate · S4 minor/nit.
Confidence is confidence that the described behavior is real, not its urgency.

## Findings

### F-AR-001 - S4 - The randomized empty-document walk does not assert the reparse-range contract

- **Severity**: S4 (test-coverage gap; no product defect)
- **Confidence**: High (directly visible in the test source; my contract battery covers the
  same path and passes)
- **Evidence**: `windows/crates/kern-core/tests/incremental_blocks.rs` asserts the new
  contract after every edit of the deterministic replays (`replay`, line 105) and of the seeded
  random walk (`randomized_edits_match_full_parse`, line 377), but
  `randomized_edits_from_empty_document` (lines 384-410) still only checks
  `assert_matches_fresh`. That is the one walk that starts with zero blocks, i.e. the
  `from_idx = 0`, no-checkpoint, whole-document-range path (`last_reparse_range` = `0..n`), and
  it is the cheapest place to pin the contract.
- **Repro**: read the test; or run the reviewer probe's `contract` mode, which applies 120
  random edits to an empty document and checks the contract after each (`PASS reparse
  contract`).
- **Expected**: after every `apply_edit`, the blocks outside `last_reparse_range` equal the
  pre-edit blocks (id, kind, leaf, containers, hash) with ranges shifted by the char delta.
- **Actual**: only the fresh-parse invariant is asserted in that walk; a regression that broke
  the contract only for the first edit of an empty document would pass this test.
- **Fix**: clone the index before the edit and add
  `assert_reparse_contract(&before, &index, &format!("step {step}"))` after
  `assert_matches_fresh`.

## What held up

I could not make the bounded audit miss a changed block. Everything below is evidence, not
assumption.

- **`last_reparse_range` is conservative in practice.** The range is
  `from_idx..from_idx + new_blocks.len()`, the suffix is the old blocks from the convergence
  cursor on, and both stop rules prove the old state at that line (a `convergeable` block start
  whose full state is its container path, or a complete checkpoint match past the edit). I
  attacked it with an independent contract oracle - 93,588 edit cases over six structured
  documents (mixed constructs, fence-heavy, list-heavy, definitions, CRLF, tables) plus an
  empty-document sequence, with insertions/deletions/replacements at block start, first char,
  middle, last char and end, and the 16-variant replacement alphabet (newline, fence, quote,
  list, indent, definition, table header, setext, CRLF, emoji, HTML). Every case checked the
  full contract field by field; 1,846 cases were also cross-checked against a fresh parse.
  Result: `PASS reparse contract`, range widths 0..102 blocks, no under-report.
- **The bounded window math.** The suffix block-count identity, the prefix/suffix lineage
  checks, the `shift` mapping, the inserted/removed phases, the prefix-array and height
  rebuilds are consistent; the debug assertion at the end of `bounded_sync` (every slot id and
  char range matches its block) never fired. A layout differential over the same edit battery
  (3,936 single-edit syncs at widths 8 and 80, reveal varied, full view compared against a
  fresh `Layout`) passed.
- **The bounded path specifically.** A new fuzz mode that forces exactly one edit and no
  width/inset/metrics change (so every sync is eligible for `bounded_sync`) passed for seeds
  0-1542 and 1544-1999: about 100,000 syncs (the 1544-1999 run alone reports 262 with a
  block-count shift). The only failing seed (1543) fails identically on `7e6f56c` and
  `08a524e`.
- **Definitions and caret widening.** The overlap audit covers every block a span can
  intersect (binary searched, +-2 margin) and compares against the current map with the
  shifted source; the caret/reveal expansion rekeys every previously revealed block. The
  definition rename/rename+width+reveal cases, the external-map cases (rebased, shifted,
  replaced identity, recovery) and the caret-past-end/`usize::MAX` cases pass.
- **Broad sweeps** (probe re-run against this tree): plain `sync` seeds 1710-3000, 50 steps -
  64,500 syncs PASS; view path seeds 0-999 - 50,000 syncs PASS; a 1,000,000-iteration
  short-document minimizer - no failing case.
- **Gates**: `cargo test --workspace --no-fail-fast` on this tree - 71 test binaries, 1,204
  passed, 0 failed; `cargo clippy --workspace --all-targets -- -D warnings` clean;
  `cargo fmt --all -- --check` clean. `layout-bench` on the 3.8 MB fixture: one-block sync
  0.084 ms vs 270.959 ms full build (3,237x, gate 20x), reproducing the latency direction. On
  the 37.9 MB fixture a one-block edit syncs in ~7.5 ms (plain block) / ~8.7 ms
  (definition-bearing block, i.e. the definition fold adds ~1 ms) under machine load - far
  below the 55-83 ms pre-039 baseline.

## Pre-existing, excluded

Each of these fails identically on the pre-039 snapshot, so none is counted against this unit
(the definitions-context residual risk is the same one KU-win-039 documented):

- Plain fuzz seed 1709 step 7 (definition-map divergence) - reproduced on `7e6f56c`.
- Plain fuzz seeds 3349 step 29 and 3715 step 97 (paragraph/definition layout divergence) -
  reproduced on `7e6f56c`.
- View-path seed 1194 step 3 - reproduced on `7e6f56c` and `08a524e`.
- Bounded-path seed 1543 step 5 - reproduced on `7e6f56c` and `08a524e`.

Residual risk (UNVERIFIED, pre-existing): the definition-context fold is a text heuristic
(`]:` or an unmatched `[`), so a definition-relevant change that leaves every folded
`(id, content hash)` pair intact could in principle keep a stale retained map. I could not
construct such a case (the multi-line label and title cases all keep the markers inside one
block or change the owning block's hash), and seed 1709 already fails on the baseline.

## Verdict

**pass-with-findings** - the reparse-bounded audit is correct on every attack I could build:
the reparse-range contract held over 93k targeted edits, the bounded path held over ~100k
focused syncs and ~200k mixed syncs, and the only failures in the sweeps reproduce on the
pre-039 baseline. The single finding is an S4 test-coverage gap in the empty-document
randomized walk.
