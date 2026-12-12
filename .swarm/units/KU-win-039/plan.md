# KU-win-039 plan

## Phase 0 - profile
- Instrument `EditorState::apply` (command dispatch, apply_edit, engine sync, definitions, decoration) and `LayoutEngine::sync` (slot rebuild, prefix arrays, per-block wrap).
- Memory: count bytes by owner (BlockIndex blocks, TextBuffer, InlineCache entries, Layout slots, display maps, decoration transient). `windows/benchmarks` rules apply.

## Phase 1 - likely targets (confirm with data)
1. `TextBuffer::apply_edit` / BlockIndex splice: per-edit rope conversions and block vector shifting.
2. `LayoutEngine::sync`: O(n) slot-vector rebuild and prefix arrays -> in-place permutation + Fenwick/order-statistic updates.
3. Allocation churn: reuse line-box vectors, `Atom` vectors, display-map entries.
4. InlineCache capacity (4096) vs a 27k-block document: miss rate on a full pass; consider byte-budget or per-block LRU.
5. Staged promotion retention: does the fully promoted document keep both staged and final representations?
6. Memory: per-char attribute overhead in decoration pieces and display entries.

## Phase 2 - A/B and regression
- command-bench mixed + per-class, layout-bench sync, a memory probe.
- Full differential suites after each change.

## Rollback
Each optimization lands as its own commit in the builder's tree; the orchestrator can revert individually.
