# KU-win-013 plan

## Approach A (chosen)
- `TextMetrics` trait: `fn advance(&self, ch: char) -> f32`, `fn line_height(&self) -> f32`, `fn ascent(&self) -> f32`. `MockMetrics` = monospace (advance 8.0, line height 20.0) plus a proportional variant for wrap tests.
- `Layout::build(index: &BlockIndex, width: f32) -> Layout`: for each block, build the `DisplayMap` (cached), wrap `display_text()` into `LineBox { block, line, source: Range<usize>, display: Range<usize>, y: f32, height: f32 }`.
- Height summary: a Fenwick tree over line heights (or a simple prefix array behind an API that can swap in a Fenwick tree); `y_for_line`, `line_at_y`, `total_height`.
- `Viewport { first_line, last_line }` from `scroll_y` and viewport height via binary search over the height summary.
- Hit testing: `caret_rect(source_offset) -> Option<Rect>` from the line box + measured x; `offset_at_point(x, y) -> Option<usize>` from the line at y then nearest caret x.
- Tests as in the brief, with a randomized generator.

## Approach B (rejected for M0)
- Full incremental layout (dirty blocks, height estimates, anchoring): needs a renderer to drive; keep the API shaped so it can be added.

## Risks
- Rounding (f32) at wrap boundaries and hit-test edges: tests use exact mock advances to avoid float fuzz; document epsilon policy.
- Tabs and wide chars: mock metrics define width; document that columns are a renderer concern.
- Widgets occupy one display unit but their pixel width is a renderer concern: `TextMetrics` gets an optional `widget_advance` hook.

## Rollback
New crate; remove from the workspace if reverted (with user approval, no deletions).
