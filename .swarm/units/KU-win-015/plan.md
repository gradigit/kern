# KU-win-015 plan

## Approach A (chosen): block-slot reuse with block-relative storage
- `LayoutEngine { index: BlockIndex, slots: Vec<BlockSlot>, summary: BlockHeightSummary, width, reveal_key }`.
- `BlockSlot { id, content_hash, reveal_key, definitions_stamp, lines: Vec<LineBox> (block-relative), height }`.
- `sync(&mut self, index: &BlockIndex, width, reveal) -> SyncStats`: diff blocks by position/id/content hash; reuse slots whose key matches; re-lay out only changed blocks; rebuild the block-level height summary (Fenwick over block heights) in O(changed log n) or O(n) if simpler, measured.
- `LayoutView` materializes absolute line boxes on demand (or a full `Layout` for the differential).
- Work proof: `CountingMetrics` wraps MockMetrics and counts measured chars.

## Approach B (rejected for now)
- Viewport-limited layout: bigger change; do reuse first because it fixes typing.

## Risks
- Line boxes currently store absolute ranges/y; the slot must store block-relative and derive absolutes, or reuse must rebase. Choose block-relative slots.
- Definitions stamp: add `BlockIndex::definition_stamp()` (cheap) or use the cached map fingerprint/identity.
- Reveal key: hash of revealed line range.
- Height summary must reproduce the exact numeric model of KU-win-013.

## Rollback
Additive API; revert the commit.
