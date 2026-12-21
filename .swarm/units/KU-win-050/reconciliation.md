# KU-win-050 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | Same-count edit leaves suffix untouched | `typing_edits_do_not_touch_the_suffix_in_a_large_document` passes (<=64-block window, <=2 point fixes, no suffix generations changed) | complete |
| AC-2 | Lookups equal fresh layout after mixed edits | `line_and_display_lookups_match_a_rebuilt_prefix_after_edits`, incremental differential suite, kern-view randomized/undo_redo suites pass | complete |
| AC-3 | Existing suites pass | workspace 1,373 passed / 0 failed / 4 ignored; clippy host+GNU, GNU check, fmt clean | complete |
| AC-4 | Measured improvement | command-bench move 0.007/0.022 ms, mixed 4,380 cmd/s; shell-bench command_mix p50 1,257 -> 207 ms | complete |
| Scope | No file outside OWN | engine.rs + tests/incremental.rs only | complete |

## Review disposition
- Orchestrator review: the first implementation saturated `block.range.start - shift`
  when rewriting a slot at position 0 under a positive lazy shift; fixed with
  `RangeShifts::reset_at` (point cancellation via two suffix adds). Verified by
  the previously failing `undo_all_then_redo_all_restores_both_ends`,
  `seeded_random_command_replay_keeps_invariants`, and
  `seeded_randomized_palette_events_keep_invariants`.
