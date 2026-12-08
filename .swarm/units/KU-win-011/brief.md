# KU-win-011 brief

## Objective
Make the inline cache store the full `InlineParse` (tree + links + spans) and add a cached decoration entry point, so repeated decoration of unchanged blocks avoids reparsing. Existing span APIs stay source-compatible.

## Why
`InlineCache` (KU-win-007) stores only `[InlineSpan]`, and `decorate_block` (KU-win-009) reparses every block on every call. A renderer walking the viewport would redo all inline work per frame. This unit closes that loop.

## Non-goals
- No UI, no layout, no display map.
- No LRU or byte-budget eviction (keep clear-on-full).

## File scope
- OWN: `windows/crates/kern-core/**`, `windows/crates/kern-bench/src/bench.rs`, `windows/crates/kern-bench/src/main.rs`, `.swarm/units/KU-win-011/build/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `cd windows && cargo build --release` succeeds.
- AC-2: `cargo test` passes, including:
  - `InlineCache::parse_tree` returns `Arc<InlineParse>` and a hit returns the identical tree;
  - `decorate_block_cached(&mut cache, index, block_index, reveal)` equals `decorate_block(index, block_index, reveal)` for the fixture and generated docs;
  - editing one block misses only that block; changing a definition misses all;
  - span-only APIs (`parse_inlines*`, `InlineCache::parse`) are unchanged and still byte-identical;
  - a seeded randomized test interleaving edits, carets, and cached/uncached decoration.
- AC-3: bench reports `inline_cache_hit_ms` for both spans and decoration (or a new `decoration_cache_hit_ms`), and the cached decoration sweep is substantially cheaper than uncached.
- AC-4: clippy `-D warnings` and fmt clean.
- AC-5: No file outside OWN scope.

## Output contract
`.swarm/units/KU-win-011/build/report.md` with API, equivalence evidence, timings, and limitations.
