# KU-win-048 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | Reveal-only sync is bounded by the caret window | `a_caret_move_in_a_large_document_touches_only_the_caret_window`: window <= 5, rebuilt <= 3 on 20k+ blocks | complete |
| AC-2 | Layout equals a fresh full build | differential oracle in the same test | complete |
| AC-3 | All existing kern-layout tests pass | 97 lib + all integration suites (incremental differential 29, wrap, shaping, widget_size, ...) 0 failed | complete |
| AC-4 | command-bench and shell-bench show the improvement | command-bench 10x move-right 5.21 -> 0.008 ms, move-down 7.04 -> 0.485; shell-bench 10x command_mix 1,915 -> 1,163 ms (see build report) | complete |
| AC-5 | Full workspace gate | recorded in the commit that lands this unit | complete |
| AC-6 | No file outside OWN scope | kern-layout engine + test, .swarm | complete |

## Review disposition
- Orchestrator review (subagent review unavailable - free usage limit): the window covers both carets and every previously revealed slot, so no stale reveal key survives; the prefix arrays are re-derived from the first change; heights update per rebuilt block; and the lineage contract is the engine's own documented precondition (already relied on by the idle early-out). No S1/S2 found.
