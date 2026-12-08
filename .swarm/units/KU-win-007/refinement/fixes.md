# KU-win-007 finding triage (2026-12-07)

## Accepted (fix now)
- **F-AR-001 / F-TR-001 / F-RR-001 (S1)** Cache key uses the block's char start while spans are byte offsets. Fix: key on `char_to_byte(block.range.start)` (a byte offset). Add a regression test: warm on `a\n\n*x*\n`, edit `a` -> `Σ`, assert the cached spans equal an uncached parse (and are in bounds).
- **F-AR-002 / F-TR-004 (S3)** The randomized test collapses to one block and probes one block per edit without asserting hits. Strengthen: generate multi-block documents, probe several blocks per edit (including middle and multi-block edits), cover definition add/remove, and assert at least some hits occur.
- **F-AR-003 (S3)** The `inline_cache_hit_ms` sweep never asserts zero misses. Record misses during the timed sweep and fail the test if any occur; document that population cost is outside the sample but inside the repetition.
- **F-TR-002 / F-RR-003 (S3/S4)** Length-changing edits shift later block starts, so the suffix misses. This is conservative and correct; document it in `cache.rs` and the brief/report, and add a test asserting correctness (cached == uncached) across length-changing edits rather than claiming only one miss.
- **F-AR-004 (S4)** Document the thread model: `InlineCache` is `Send + Sync` but requires `&mut self` per operation, and returned `Arc` spans stay valid after eviction.
- **F-TR AC-5 note** The KU-win-007 commit included `wiki/log.md` (DENY in the brief); the orchestrator, not the builder, made that change. Correct the reconciliation record.

## Deferred (next units)
- **F-TR-003 (S3)** Every edit drops the cached DefinitionMap, so the first parse after an edit pays an O(document) rebuild. Defer incremental definition maintenance.
- Eviction policy (LRU / byte budget), `Vec → Arc<[T]>` copy on miss, API naming, manual parser version - defer with notes.
- Decoration model v1 and viewport/UTF-16 - next units per the brainstorm.

## Rejected
- None.
