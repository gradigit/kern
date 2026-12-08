# KU-win-011 finding triage (2026-12-07)

## Accepted (fix now)
- **F-AR-001 / F-TR-001 (S3/Low)** `parse_tree` can serve a stale `LinkTarget::Reference::def_epoch`: the cache key uses the definitions fingerprint, which ignores attribution, while the cached tree embeds the epoch, which changes on attribution-only edits (unshadowing an identical duplicate, trailing whitespace). Fix: include a definition identity that covers epochs in the cache key (e.g. `DefinitionMap::identity()` hashing label + epoch pairs), or drop `def_epoch` from the cached payload. Add the unshadowing repro as a test.
- **F-AR-002 (S4)** The seeded interleaving test warms the entry with `parse_tree` immediately before `decorate_block_cached`, so the decoration call can never miss. Restructure so both paths can miss (e.g. probe a different block or clear between).
- **F-AR-003 (S4) / F-TR nits** Bench: alternate reveal by sample position, not document block index; sample more than one caret per block; either measure the ~1.20x cold-`parse` tree-fold regression or correct the report wording to say it is unmeasured.

## Deferred
- Byte-budget eviction, per-viewport pinning, block-relative ranges, `CacheStats` scenarios - after measurement.
- Display map + UTF-16, Windows shell prototype - next units.

## Rejected
- None.
