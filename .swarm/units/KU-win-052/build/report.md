# KU-win-052 build report - in-place suffix splice in `BlockIndex::apply_edit`

Status: **COMPLETE** (implemented, reviewed, gated).

## Change
`windows/crates/kern-core/src/block_index.rs`: replaced the suffix
`drain(...).collect()` into three temporary vectors + truncate + extend with a
single `Vec::splice(from_idx..suffix_start, new_blocks)` per parallel vector,
followed by one pass shifting the kept suffix ranges by `delta`. Id
preservation when replaced/new block kinds align is checked on the old slice
before the splice. No temporary suffix allocation, and the suffix moves at most
once (zero moves when the replaced block count matches).

## Evidence
- Full workspace gate: 1,373 passed; 0 failed; 4 ignored; clippy host + GNU
  `-D warnings`, GNU check and fmt clean.
- `command-bench` 10x fixture (37.9 MB, 270,960 blocks, post-splice release
  build): index-build 694.889 ms; state-build p50 3,373.610 ms; move-right
  p50 0.007 ms; move-down p50 0.021 ms; insert p50 **0.139 ms**; backspace p50
  **0.128 ms**; undo p50 **0.110 ms**; mixed 30 commands in 0.001 s ->
  **20,389.618 commands/s** (rebuilds 25). Compared with KU-win-050 pre-splice
  insert 0.66-0.72 ms / backspace 0.65-0.69 ms / mixed 4,380 cmd/s.

- `shell-bench` 10x fixture (37.9 MB), 10 runs / 2 warmup, post-splice release
  build: command_mix_ms p50 **33.797 ms** (min 32.824, max 34.232, CV 1.37%)
  vs KU-win-051 **126.445 ms** and KU-win-049 **1,257 ms** (37x overall);
  decoration_sweep_ms p50 17.511 (CV 1.49%), find_query_ms p50 17.591
  (CV 1.39%), open_to_first_layout_ms p50 3,859.187 (CV 2.09%); variance gate
  passed (all rows CV < 10%); `claim_safe` remains false because 10 runs is
  below the 50-run claim floor and the tree was dirty during measurement.
  Per-event mix (20 steps): text 4.30, backspace 11.77, undo 3.83, redo 11.60,
  down 0.56, up 0.48, left 0.15, right 0.13 ms (text ~0.22 ms/event,
  backspace/redo ~0.59 ms/event).

## Review disposition
- Orchestrator review: splice indices (`from_idx..suffix_start`,
  `suffix_new_start = from_idx + reparse_len`), id reuse check and checkpoint
  alignment are identical to the previous drain/extend semantics; the
  randomized replay and undo/redo suites pass.
