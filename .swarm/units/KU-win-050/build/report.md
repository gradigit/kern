# KU-win-050 build report - lazy suffix shifts and Fenwick prefix counts

Status: **COMPLETE** (implemented, reviewed, gated).

## Change
`windows/crates/kern-layout/src/engine.rs`:
- `BlockCounts`: Fenwick trees replacing the flat `line_starts` / `display_starts`
  arrays; same-count edits update one block in O(log n), lookups are prefix sums
  and order-statistic descent.
- `RangeShifts`: position-keyed Fenwick suffix-add trees for block byte and char
  ranges; a same-count edit records the delta at the suffix start instead of
  rewriting every trailing slot. Structural edits (`shift != 0`) and the general
  sync path materialize the shifts into the slots and reset the trees.
- `bounded_sync`: re-keys and rebuilds only the reparse window; caret/revealed
  blocks outside the window are point-fixed after the window instead of widening
  it to the whole document.
- `RangeShifts::reset_at`: a rewritten slot cancels the accumulated shift at its
  exact position before storing its absolute range, so a positive lazy shift can
  never saturate against a rewritten range (found by the randomized undo/redo
  suite, fixed with two suffix adds).
- All `LayoutView` range/line/display queries read the shift-aware/Fenwick views.

`windows/crates/kern-layout/tests/incremental.rs`: two new regression tests
(`typing_edits_do_not_touch_the_suffix_in_a_large_document`,
`line_and_display_lookups_match_a_rebuilt_prefix_after_edits`).

## Evidence
- `cargo test -p kern-layout --test incremental`: 32 passed; 0 failed; 0 ignored.
- Full workspace gate (combined with KU-win-051/052): 1,373 passed; 0 failed;
  4 ignored; clippy host + `x86_64-pc-windows-gnu` with `-D warnings` clean; GNU
  `cargo check` clean; `cargo fmt --all -- --check` clean.
- `command-bench` 10x fixture (37.9 MB, 270,960 blocks, 3 runs): index-build
  ~645-655 ms; state-build p50 ~3.18-3.29 s; move-right p50 0.007 ms; move-down
  p50 0.022 ms; insert p50 0.66-0.72 ms; backspace p50 0.65-0.69 ms; undo
  ~0.65 ms; mixed ~4,380 commands/s.
- `shell-bench` 10x fixture, 10 runs / 2 warmup, before the KU-win-051 dirty
  snapshot: command_mix_ms p50 **207.311 ms** (min 199.239, max 243.152,
  CV 6.63%) vs KU-win-049 pre-optimization **1,257 ms**; variance gate passed.
  Per-event mix (20 steps): text 28.84, backspace 69.60, undo 28.84, redo 69.75,
  down 0.94, up 0.43, left 0.20, right 0.15 ms; the remaining backspace/redo
  cost was the O(n) dirty comparison, addressed in KU-win-051.

## Review disposition
- Orchestrator review: audited raw range reads (all general-path reads happen
  after `materialize_ranges`), structural-edit resize ordering, and the
  reveal-key point-fix skip conditions; the randomized suites exposed and
  verified the shift-saturation fix.
