# KU-win-009 brief

## Objective
Extend the decoration model to block-level Markdown structure: hide or style the markers that belong to blocks (heading `#`, blockquote `>`, list bullets/numbers, task checkboxes, reference-definition lines, table delimiter rows, fenced-code fences), with line-scoped caret reveal.

## Why
KU-win-008 covers inline constructs only; reference-definition blocks still render as visible text and block markers are not modeled. WYSIWYG needs every source marker accounted for.

## Non-goals
- No UI, no layout, no widget rendering beyond data.
- No table cell editing model.

## File scope
- OWN: `windows/crates/kern-core/**`, `.swarm/units/KU-win-009/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including:
  - `decorate_block(index, block_index, reveal) -> Vec<DecorationPiece>` (or an equivalent API) that tiles every block exactly, for all 13 block kinds;
  - heading `#` markers hidden unless the caret line is the heading; list bullets/numbers hidden unless the caret line is in that item; `>` markers hidden unless the caret line is in the quote; reference-definition blocks fully hidden (never revealed by caret); task `[ ]`/`[x]` rendered as a widget or a styled marker;
  - fenced code: fences hidden (or styled) when the caret is outside, visible when inside;
  - table delimiter row hidden; cell pipes styled;
  - caret reveal is line-scoped and flips exactly the pieces on that line;
  - a seeded randomized test asserting exact tiling and that hidden ranges are always source markers (prefix-derived from the block scanner), plus the existing inline decoration tests still passing.
- AC-3: clippy `-D warnings` and fmt clean.
- AC-4: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-009/build/report.md` with API, tiling/hiding coverage, and limitations.
