# KU-win-009 plan

## Approach A (chosen)
- New `HiddenBlock { role: BlockMarkerRole }` piece kind (HeadingHash, QuoteMarker, ListMarker, TaskBox, TableDelimiter, CodeFence, Definition) rather than overloading `marker_of`.
- `decorate_block(index, block_index, reveal: Reveal) -> Vec<DecorationPiece>` where `Reveal { caret: Option<usize> }` reveals block markers only for the caret's line (line-scoped), and reference definitions are never revealed.
- Reuse the block scanner's known structure (block kind, leaf, containers, line starts) rather than re-parsing prefixes; a shared line-prefix matcher inspects each line's marker characters.
- The existing inline decoration runs inside the non-marker ranges; block pieces wrap them and the combined output tiles the block.

## Approach B (rejected)
- Sentinel `marker_of` values: loses the block-marker role and mixes coordinate systems.

## Risks
- Container markers on continuation lines (known gap from KU-win-008).
- Task checkboxes are inline-ish but block-owned; pick one owner and test it.
- Fence info strings and table delimiter details.
- Exact tiling when block and inline pieces meet.

## Rollback
Additive module; revert the commit.
