# KU-win-007 plan

## Approach A (chosen)
- `InlineCache { entries: HashMap<CacheKey, Arc<Vec<InlineSpan>>>, max_entries, hits, misses }`.
- `CacheKey { block_id: u64, content_hash: u64, start: usize, defs_fingerprint: u64, parser_version: u16 }`.
- `parse(&mut self, index: &BlockIndex, block_index: usize) -> Arc<Vec<InlineSpan>>`: on hit return the Arc; on miss compute with `parse_inlines_with(index, block_index, index.definitions())`, insert, evict-all if over capacity (simple; LRU later).
- Tests use a small helper to count hits/misses.

## Approach B (rejected for v1)
- LRU eviction: more code, unproven need; a bounded map with clear-on-overflow is enough until measurements say otherwise.

## Risks
- Key must include the block start because spans are absolute document offsets; identical content at a different position must not hit.
- `parser_version` guards against algorithm changes.
- Memory bound: max entries configurable; default e.g. 4096.

## Rollback
Additive module; revert the commit.
