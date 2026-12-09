# KU-win-016 finding triage (2026-12-09)

## Accepted (fix now)
- **F-AR-001 / F-RR-001 (S2)** The definitions stamp is incomplete: it folds only blocks containing `]:`, but a multi-line label (`[a\nup\n]: /two`) can start in one block and end in another, so an edit in the start block changes a definition while the stamp stays identical and stale slots keep hiding visible text. Fix: derive the stamp from the actual definition identity/spans (not a `]:` heuristic), and add the reproduced `EditorState` case (`display 0..19` vs fresh `0..30`) plus the map-level rebase case.
- **F-AR-002 / F-RR-003 (S2)** `has_no_block_claims` uses the same `]:` per-block assumption, so a block intersected by a crossing definition span is decorated as plain text even with a correct map (`display 0..18` vs fresh `0..15`). Fix: check whether any definition span intersects the block, not whether the block text contains `]:`.
- **F-AR-005 / F-RR-002 (S3)** `LayoutEngine::new` initializes `last_revision: 0`, so constructing from an index with one prior edit double-applies that edit's delta. Fix the initialization and add a test.
- **F-AR-003 / F-TR (S3)** The `definition-rebuilds` work counter only sees empty→filled transitions, so it reports 0 even when a definition-changing edit rebuilds the map. Fix the counter (count builds, not transitions) and make the test able to fail.
- **F-AR-004 (S4)** `sync_with_definitions` ignores the caller's map when the idle early-out fires, contrary to its docs. Fix or correct the docs.
- **F-TR (Low)** The span parameter duplicates `DefinitionMap::spans()` with no consistency check: debug-assert consistency or remove the parameter.
- **F-TR (Low)** `rebase` doc overstates identity exactness (epochs/identity are kept when the owning block changes outside a span): correct the doc.
- **F-TR (Low)** The multi-edit sync fallback has no test: add one.
- **F-TR (Low)** `EditorState::new` still forces the definition parse the marker-free fast path was meant to skip: fix or document.
- **F-RR-004 (S4)** `assert_caret_legal` compares block-relative entry ranges to absolute caret offsets, weakening the widget check: fix to absolute.

## Deferred
- Perf Tier 0+1 profiling (the ~17 ms unattributed in insert; `apply_edit` dominates at ~16.5 ms) - next unit.
- Viewport-limited layout, order-statistic slots, shell M0 - later units.

## Rejected
- None.
