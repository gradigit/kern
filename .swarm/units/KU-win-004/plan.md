# KU-win-004 plan

## Approach A (chosen): line-oriented block scanner + dirty-range expansion
- Maintain a `Vec<Block>` with `{ id, kind, range }` plus a container stack at each block start.
- On edit, expand the dirty range to the containing block plus following blocks whose container state may change (open list, blockquote, fence, table), reparse that slice, and splice.
- Compare against a full parse in tests; normalize block kinds and ranges before asserting.
- Convergence check: after reparsing, stop when the container stack and block kind match the previously parsed state.

## Approach B (rejected for now)
- tree-sitter incremental parsing: adds a C dependency and a grammar; the invariant testing would still be needed. Revisit only if the hand-written scanner cannot meet correctness.

## Risks
- Setext headings and fence closing can change block boundaries far from the edit; the expansion rule must handle them (tests will catch).
- Reference definitions affect earlier inline parses; block-level index only records them, inline invalidation comes later.
- Performance: expansion too wide makes the unit pointless; measure the ratio.

## Rollback
The new module is additive; revert the commit if needed.
