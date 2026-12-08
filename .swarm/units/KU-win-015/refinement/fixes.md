# KU-win-015 finding triage (2026-12-09)

## Accepted (fix now)
- **F-AR-001 (S2)** Edit-delta derivation trusts id matching: it can wrap to an inverted range and panic in `DisplayMap::from_pieces`, or silently store a wrong source range that flips the reveal key and serves stale decoration. Fix: trust deltas only for surviving blocks (`content_hash` match), use checked arithmetic, and fall back to the rope when more than one edit happened since the last sync. Add the reproduced cases as tests.
- **F-AR-002 (S2)** Reveal key is the absolute caret, but decoration depends on the caret's position inside the block; a block moving under a stationary caret reuses a map for a different local reveal. Fix: key on the block-relative caret (clamped), pass the raw caret to decoration. Add the repro test.
- **F-AR-004 / F-TR-001 (S2/High)** The retained `DefinitionMap` is not refreshed when the document grows from zero blocks (`old_len > 0` guard), so a new document gaining a definition and a reference lays it out unresolved. Fix: drop the guard; add the empty-to-nonempty differential case.
- **F-AR-003 / F-TR-002 (S3/Medium)** `LayoutView::block_display_map` returns absolute source ranges from the block's old position after edits above it. Fix: store maps block-relative and rebase, or rebuild on move; test.
- **F-AR-005 (S3)** Out-of-range caret (`usize::MAX`) clamping differs between `Layout` and the engine key. Fix: key against the clamped caret.
- **F-TR-003 (Medium)** No same-document contract on `sync`; ids restart per document and syncing an unrelated index can panic. Fix: document and enforce (assert or return an error) that `sync` takes the same document lineage.
- **F-TR (Medium/Low)** Idle sync revision early-out; add the `LayoutView` hit-testing/mapping surface the view needs; remove the dead per-sync `InlineCache`; include `leaf`/`container_path` in the key; fix anchor drift within a block or document it.
- **F-AR-006 (S4)** Infinite line height: engine `inf` vs `Layout` `NaN`. Align or document.
- **F-TR report issues** Correct the fractional-height claim, claim arithmetic, and add a memory number.

## Deferred
- **F-TR-005 (Medium)** The kern-core seam that parameterizes the definition span list (`decorate_block_with_definitions` / `parse_tree_with`) is in a DENY crate for this unit; it is the next unit, together with `DefinitionMap::rebase`.
- Order-statistic block structure - only after measurement.
- Viewport-limited layout, view integration, shell M0 - later units.

## Rejected
- None.
