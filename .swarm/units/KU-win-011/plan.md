# KU-win-011 plan

## Approach A (chosen)
- Change `InlineCache` entries to `Arc<InlineParse>`; `parse` becomes a spans view over the cached tree (`Arc<[InlineSpan]>` derived once and stored alongside, or cloned slice) so existing callers keep working.
- New `parse_tree(&mut self, index, block_index) -> Arc<InlineParse>` and `decorate_block_cached(&mut self, index, block_index, reveal) -> Vec<DecorationPiece>`.
- Key stays `(block_id, content_hash, start_byte, definitions fingerprint, parser version)` plus a decoration version if the decoration algorithm changes.
- Tests compare cached vs uncached outputs and hit/miss counts.

## Approach B (rejected)
- A separate decoration cache: two caches to invalidate; store the parse once and decorate from it.

## Risks
- `InlineParse` is larger than spans; memory bound per entry.
- Decorating from a cached parse must use the same caret/reveal semantics.
- Span API compatibility (`Arc<[InlineSpan]>` return type).
- `Content` / link payload lifetime inside the cached tree.

## Rollback
Revert the commit; the span-only cache remains.
