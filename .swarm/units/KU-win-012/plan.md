# KU-win-012 plan

## Approach A (chosen)
- `DisplayMap::build(index, block_index, reveal) -> DisplayMap` from the block's decoration pieces.
- `DisplayEntry { source: Range<usize>, display: Range<usize>, kind: DisplayKind }` where `DisplayKind::{Text, Hidden, Widget, LineBreak}`.
- `DisplayMap { entries, source_to_display(offset, affinity), display_to_source(offset), line_starts, display_len }`.
- Widths: Text -> source slice's UTF-16 length; Hidden -> 0; Widget -> 1 (or a declared width); LineBreak -> 1 (the newline is displayed as a line break but contributes no visible glyph; count it as one display unit or handle lines separately).
- Affinity enum `Before`/`After` (or Upstream/Downstream) for ambiguous source positions (inside hidden ranges).
- Lines: split display units at visible `\n`; CRLF counts as one break; no trailing empty line unless the source ends with a visible newline and the model wants it.
- Tests as in the brief.

## Approach B (rejected)
- UTF-16 offsets relative to each block and summed lazily: more error-prone at widget/hidden boundaries; absolute display offsets are simpler to test.

## Risks
- Widget width policy (1 unit vs glyph width) must be explicit; layout later assigns real widths.
- Tabs: UTF-16 width 1 but display columns differ; the map is about UTF-16, not columns - document.
- Hidden ranges at block edges and affinity.
- Surrogate pairs: source is UTF-8, display is UTF-16; astral chars are 2 UTF-16 units.

## Rollback
Additive module; revert the commit.
