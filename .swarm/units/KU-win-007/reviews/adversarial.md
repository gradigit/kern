# KU-win-007 adversarial review: bounded inline span cache

- **Unit:** KU-win-007 (bounded inline span cache)
- **Commit under review:** `05d2675` "Add bounded inline span cache (KU-win-007)"
- **Reviewer:** adversarial subagent
- **Date:** 2026-12-08
- **Scope:** read-only review of `windows/crates/kern-core/src/{cache,inline,block_index}.rs`, `windows/crates/kern-bench/src/bench.rs`, and the unit brief/plan/build report/reconciliation. Scratch probes under `.swarm/scratch/KU-win-007/cache-probe/`; no repository source was modified.
- **Method:** static analysis against the span contract, plus executable probes: targeted key attacks, edit-kind matrix, capacity/panic edges, Arc aliasing, a replay of the shipped randomized test with instrumentation, and a replica of the bench's cache population.
- **Severity:** S1 = blocker (wrong results or panic on a reachable path) · S2 = major · S3 = minor · S4 = nit.

## Findings

### F-AR-001 · S1 · The cache key stores the block's *char* offset while spans are *byte* offsets, so equal-char-count multibyte edits return stale spans

- **Confidence:** high (reproduced, including a non-char-boundary span).
- **Where:**
  - `windows/crates/kern-core/src/cache.rs:23-29` - `CacheKey { ..., start: usize, ... }`.
  - `windows/crates/kern-core/src/cache.rs:71-77` - `start: block.range.start`.
  - `windows/crates/kern-core/src/block_index.rs:4-6, 93-110` - `Block::range` is in **char** offsets ("char offsets, matching `TextBuffer`'s addressing").
  - `windows/crates/kern-core/src/inline.rs:119-122` - spans are shifted by `start_byte = buffer.char_to_byte(block.range.start)`.
  - `windows/crates/kern-core/src/buffer.rs:166-172` - `char_to_byte` depends on the whole prefix.
- **Why it breaks:** the span output is `f(block source, start_byte, definitions, parser)`. The key records `start` as a char offset, but `start_byte` is a function of the byte lengths of everything before the block. An edit that keeps the char count (so every later block keeps its id, char start and content hash) but changes the byte count (multibyte replacement) leaves every key field unchanged, so later blocks hit with spans computed for the old byte origin.
- **Repro** (`cd .swarm/scratch/KU-win-007/cache-probe && CARGO_TARGET_DIR=$PWD/../../target cargo run --offline --bin cache-probe`):
  1. `BlockIndex::new("abc\n\npara *em* tail\n")`, cache block 1.
  2. `index.apply_edit(0..3, "ébc")` - 3 chars replaced by 3 chars, +1 byte.
  3. `cache.parse(&index, 1)` vs `parse_inlines(&index, 1)`.
- **Expected:** the hit returns spans identical to the uncached parse (`*em*` at byte 10..14).
- **Actual:** a hit is served (`hits=1 misses=1`) with the old absolute byte ranges; `cached = [("Emphasis", " *em")]`, `uncached = [("Emphasis", "*em*")]`. Block 1 still starts at char 5; its byte start moved 5 → 6.
- **Variants reproduced:**
  - Shrinking prefix (`ébc` → `abc`): cached span text `em* ` instead of `*em*`.
  - Shared cache across two indexes (the bench does exactly this): doc A `"é\n\npara *em*\n"` (block 1 at char 3, byte 4) and doc B `"a\n\npara *em*\n"` (char 3, byte 3) collide; B receives A's spans.
  - **Panic path:** `"abc\n\né*em* tail\n"`, edit `0..3 → "ébc"`, cache block 1. The stale span is `7..11`, which is **not on a char boundary** in the new document (byte 7 is inside `é` at 6..8). Any consumer doing `&document[span.range]` - the slicing the `inline.rs` module docs promise - panics.
- **Why no test caught it:** the shipped randomized test (`cache.rs:170-196`) probes one random block and its edits collapse the document to a single block 92% of the time (see F-AR-002); a 20-seed replay probing *every* block also found no mismatch because the fuzz edits rarely leave a suffix block with a preserved identity.
- **Fix:** key on the byte offset, not the char offset:
  `start: index.text_buffer().char_to_byte(block.range.start)` (optionally keep the char offset as a separate diagnostic field, and add the block length as the brainstorm suggests). Add a regression test: multi-block document, edit a prefix block replacing one ASCII char with one multibyte char, then assert every later block's cached spans equal the uncached spans and lie on char boundaries. This is a one-line production fix plus one test.

### F-AR-002 · S3 · The seeded randomized cache test barely exercises the cache: the document collapses to one block and hits are rare

- **Confidence:** high (instrumented replay of the exact shipped seed).
- **Where:** `windows/crates/kern-core/src/cache.rs:170-196` (`stays_bounded_and_agrees_with_uncached_parses_under_random_edits`).
- **Evidence:** replaying the shipped seed `0xC0FF_EE00` with the same edit generator, probing *all* blocks after every edit: block-count histogram over 300 steps `{0: 2, 1: 277, 2: 14, 3: 5, 4: 2}` and `24` hits vs `304` misses total (`.swarm/scratch/KU-win-007/cache-probe/src/bin/p5c.rs`). With one block there is no suffix to go stale; the test only compares one random probe anyway. It also never asserts that any hit occurred, so a cache that always missed would pass.
- **Expected:** a randomized test that meaningfully interleaves edits and cached/uncached parses (AC-2), i.e. many multi-block steps with real hits.
- **Actual:** 92% of steps are single-block; the hit path is exercised ~24 times in 300 steps and never in the multi-block/suffix configuration that F-AR-001 needs.
- **Fix:** anchor edits inside a chosen block's text (never delete blank lines), keep a fixed multi-block skeleton, probe every block after each edit, and assert a minimum hit count. Add the targeted multibyte-prefix test from F-AR-001 - random fuzz alone will not find this class.

### F-AR-003 · S3 · `inline_cache_hit_ms` measures only the fits-in-cache case and never verifies it measured hits

- **Confidence:** high.
- **Where:** `windows/crates/kern-bench/src/bench.rs:317-344`.
- **Evidence:** the cache is populated with exactly as many entries as its capacity (`inline_blocks.len() + reference_index.blocks().len()`), so the measured sweep is guaranteed to be all hits - reproduced with the real fixture: capacity 206 → second sweep `hits=206 misses=0` (`.swarm/scratch/KU-win-007/cache-probe/src/bin/p7.rs`). But the metric never asserts `cache.misses()` is unchanged during the timed sweep, so a capacity off-by-one or a key regression would silently report a mix of hits and misses as "cache hit". The over-capacity regime is unmeasured: capacity 103 → `hits=0 misses=206`, capacity 16 → `hits=0 misses=206`. The default capacity (4096) is far below the fixture's 27096 blocks, so a full-document sweep gets zero hits; only viewport-sized sweeps fit. Also, the population loop runs inside the timed closure (outside `started`), so each repetition pays the full parse cost unmeasured - with a ~0.01 ms hit sweep the batch repeats ~20k times, making this metric's wall time dominated by unmeasured population work.
- **Expected:** a "hit" metric that proves it measured hits, and ideally one pressure sample so eviction changes are observable.
- **Actual:** comments claim "every lookup is a hit" but nothing enforces it; only the best case is measured.
- **Fix:** assert `cache.misses()` did not change across the timed sweep (or return hit/miss counts in the sample), and add a capacity-pressure case (or document explicitly that clear-on-full gives 0 hits above capacity).

### F-AR-004 · S4 · Thread-safety and value-lifetime properties of `InlineCache` are undocumented

- **Confidence:** high (compile-time check).
- **Where:** `windows/crates/kern-core/src/cache.rs:31-45` (struct docs), `:67` (`parse(&mut self, ...)`).
- **Evidence:** `InlineCache` is automatically `Send + Sync` (`HashMap<CacheKey, Arc<[InlineSpan]>>` is `Send + Sync`; asserted in the probe), but `parse` takes `&mut self`, so it is usable by one thread at a time; concurrent use needs external locking. Returned `Arc<[InlineSpan]>` values stay valid after a cache clear, so the entry bound is not a bound on live span memory. Neither point is stated.
- **Expected:** docs say how the cache may be shared and that handed-out spans outlive eviction.
- **Actual:** the struct docs describe keying and eviction only.
- **Fix:** one paragraph: "`Send + Sync`, but `&mut` per operation; one owner at a time. Values are immutable `Arc`s and outlive eviction; `max_entries` bounds cached entries, not bytes or live span lists." (The brainstorm's byte-budget note is the natural follow-up.)

## What held up

- **Key fields other than `start`:** `content_hash` covers the raw block slice including container markers; the definitions fingerprint covers effective resolution; the parser version guards algorithm changes. Editing a definition's destination invalidated every entry (misses 2 → 4), removing a definition invalidated the remaining block (1 → 2), and adding a definition invalidated all (probes P2'/P2''/P9).
- **Edit-kind matrix (ASCII, so F-AR-001 cannot explain anything):** insert/delete/replace in paragraphs, list items and blockquotes, block merge/split, fence open/close, setext promotion, table-row edit, definition label change/add, whole-block delete, new block at start - cached == uncached for every block in all 14 cases (P9, 0 failures).
- **Two identical blocks at different positions:** the start offset is part of the key, so they never share an entry (by construction; no collision found).
- **Boundedness:** `len() <= capacity()` is an invariant of `parse` (hit path never inserts; miss path clears when `len >= max` then inserts one), and probes with `max_entries = 0` (clamped to 1) and alternating blocks stayed correct and bounded. Clear-on-full only discards entries that are recomputed correctly on the next miss.
- **No panics:** empty document, out-of-range block index (`usize::MAX`), capacity 0, and definition-less documents all return safely. Out-of-range parses return an empty span list without touching the counters.
- **Aliasing:** values are immutable `Arc<[InlineSpan]>` with no interior mutability; a hit returns the same allocation (`Arc::ptr_eq == true`) and callers cannot observe mutation. `InlineSpan` is `Send + Sync`.
- **Bench fairness of the comparison itself:** parse and hit metrics sweep the same stratified block set plus the reference section, and the hit path includes key construction and definition fingerprint lookup, so it is a fair re-render cost comparison (0.008-0.012 ms vs 0.61-0.68 ms, load-affected as reported).
- **Tests/format:** the four cache tests pass and `cargo fmt --check` is clean.

## Verdict

**fail** - blocked on **F-AR-001**: a cache hit can return spans that are shifted by the byte delta of an earlier edit and can land inside a multibyte character, violating the cache's core "hit equals uncached" contract and potentially panicking consumers that slice the document with span ranges. F-AR-002 and F-AR-003 explain why the existing tests and bench did not detect it; both should be fixed in the same change as the one-line key fix. Everything else reviewed held up.
