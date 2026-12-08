# KU-win-014 plan

## Approach A (chosen)
- `EditorState { index: BlockIndex, layout: Layout, caret: Caret { offset, affinity }, selection: Selection { anchor, head }, scroll_y: f32, viewport_height: f32 }`.
- `Command` enum (Move, Select, Insert, Backspace, Delete, Enter, Join, Undo, Redo, Scroll) applied by `EditorState::apply(command) -> EditOutcome`.
- Motions computed over the display map (visual lines) for up/down/page, and over source + grapheme boundaries for left/right; hidden markers are one atomic stop.
- Edits call `BlockIndex::apply_edit`; after each edit, rebuild the affected layout (full rebuild in M0; incremental later) and clamp the caret.
- Undo/redo: store inverse edits with grouped runs; a `History` with documented grouping.
- Reveal-aware layout: add `Layout::build_with(index, width, reveal)` in kern-layout (or a view-side wrapper that passes `Reveal` into `decorate_block`), so markers on the caret line are visible and heights update.
- Event trace: `Vec<Command>` replay for tests; a reference `String` model for document parity.

## Approach B (rejected for M0)
- Dirty-region incremental layout inside the view: correctness first; the layout API is ready for it later.

## Risks
- Motion edge cases at wrap boundaries and hidden markers; the matrix test must cover them.
- Undo grouping semantics must be explicit and tested.
- Rebuilding layout per command is slow on the 3.8 MB fixture; the throughput benchmark will document it.

## Rollback
New crate; remove from the workspace with user approval if reverted.
