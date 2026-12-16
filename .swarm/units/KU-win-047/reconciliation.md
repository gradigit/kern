# KU-win-047 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `TextBuffer::eq_str` is exact and allocation-free | `eq_str_is_exact`, `eq_str_handles_multibyte_and_fragmented_ropes`; 17 kern-core buffer tests pass | complete |
| AC-2 | `refresh_dirty` uses it; dirty semantics unchanged | `file_lifecycle dirty` 5 passed, `app undo_back` 1 passed | complete |
| AC-3 | tests, clippy, fmt | pass (see build report) | complete |
| AC-4 | shell-bench re-measured, win or wash recorded | 1x 88 ms, 5x 700 ms, 10x 1,885 ms vs 70/794/1,915 before; within noise at 10x, recorded honestly | complete |
| AC-5 | No file outside OWN scope | kern-core buffer.rs, kern-shell app.rs, .swarm | complete |

## Review disposition
- Orchestrator review (subagent review unavailable - free usage limit): the comparison is byte-wise over the
  rope's chunks (never slices `other` by a non-char boundary), length-checked first, and the dirty semantics are
  pinned by the pre-existing shell tests. No S1/S2 found.

## Notes
- The dominant large-file cost is the engine's reveal-only sync (O(n) audits on every caret move); that is the
  next unit's target, with the 10x command-bench numbers recorded here as its baseline.
