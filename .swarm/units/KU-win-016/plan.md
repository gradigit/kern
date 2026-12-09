# KU-win-016 plan

## Approach A (chosen)
- kern-core:
  - `pub fn decorate_block_with_definitions(index, block_index, reveal, definitions: &DefinitionMap, definition_spans: &[Range<usize>]) -> Vec<DecorationPiece>`;
  - `InlineCache::parse_tree_with(&mut self, index, block_index, definitions, spans)`;
  - `DefinitionMap::rebase(at: usize, delta: isize)` shifting stored spans and block attribution (or a `Spans` wrapper);
  - `BlockIndex::last_edit() -> Option<Edit { range, removed, inserted }>`.
- kern-view:
  - hold a `LayoutEngine` instead of a `Layout`;
  - after each command, call `engine.sync(&index, width, reveal, anchor)`;
  - keep a retained `DefinitionMap` updated by `rebase(last_edit)` and pass it into decoration.
- Work proof: `CountingMetrics`/a parse counter asserts the definition map is not rebuilt for a claimed-block edit.

## Approach B (rejected)
- Fork block-claim policy into kern-layout: ~800 duplicated lines and a second source of truth.

## Risks
- `rebase` correctness for multi-line definitions and overlapping edits; fall back to a full rebuild when the edit envelope is uncertain.
- Retained `DefinitionMap` spans must match the current document or decoration hides the wrong ranges; a stamp/hash check guards it.
- View integration changes caret anchoring; the differential test against a fresh build is the guard.

## Rollback
Revert the commit; the previous full-rebuild path remains available behind the old API.
