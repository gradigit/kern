# Adversarial review - KU-win-011 (InlineParse in the inline cache + cached decoration)

- **Unit:** KU-win-011 - cache the full `InlineParse`, add `parse_tree` and `decorate_block_cached`.
- **Reviewer:** adversarial subagent (read-only on the repository; all probes in `.swarm/scratch/KU-win-011/adv/`).
- **Scope:** `cache.rs`, `decoration.rs`, `inline.rs`, `block_index.rs`, `definitions.rs`, `tests/decoration.rs`, `kern-bench/src/bench.rs`, plus the unit's brief/plan/build report.
- **Severity scale used below:** S1 = wrong output/data loss on a common path; S2 = correctness bug in an advertised contract; S3 = edge-case divergence with limited impact; S4 = nit/coverage or documentation gap.
- **Verdict:** **pass-with-findings** (one S3 correctness divergence in the cached tree's metadata, two S4 coverage/report nits; cached decoration and the span API held up under every probe I ran).

---

## Findings

### F-AR-001 - `parse_tree` serves a stale `def_epoch` after attribution-only definition changes (S3, confidence: high)

**Evidence.**
- The cache key uses only the definitions *fingerprint*: `windows/crates/kern-core/src/cache.rs:140` (`definitions: index.definitions().fingerprint()`), key struct at `cache.rs:33-40`.
- `InlineParse` is not just spans: `LinkTarget::Reference` carries `def_epoch` (`windows/crates/kern-core/src/inline.rs:137-157`), filled from `Definition::epoch` at `inline.rs:795`.
- The fingerprint is deliberately blind to attribution: "Block attribution and the identity of shadowed duplicates are deliberately not part of it - they do not change what resolves" (`windows/crates/kern-core/src/definitions.rs:245-259`, `map_fingerprint` at `definitions.rs:300-310`).
- The epoch is deliberately sensitive to attribution: it "changes whenever anything observable about the effective definition changes - ... the removal of an earlier duplicate that makes another definition effective (even an identical one, whose block id differs)" (`definitions.rs:88-101`, `definition_epoch` at `definitions.rs:279-297`).
- This was harmless while the cache stored spans only (spans do not contain epochs). Storing the whole tree makes the fingerprint insufficient: the tree embeds a value that the fingerprint intentionally ignores.
- The unit's own seeded test asserts the contract that this breaks: `assert_eq!(*tree, parse_inline_tree(&index, block))` at `cache.rs:580-584`.
- `decorate_block_cached` is not affected in output: decoration consumes only destination/title/alt (`decoration.rs:1137-1154`), never `def_epoch`.

**Repro.** `.swarm/scratch/KU-win-011/adv/tests/attack.rs::duplicate_definition_attribution_change_is_served_stale`:

```rust
let mut index = BlockIndex::new("use [a]\n\n[a]: /url\n\n[a]: /url\n");
let mut cache = InlineCache::with_capacity(16);
let before = cache.parse_tree(&index, 0);          // def_epoch E1
let first = index.blocks()[1].range.clone();
index.apply_edit(first, "");                       // second, identical def becomes effective
let cached = cache.parse_tree(&index, 0);          // hit: same id/hash/start/fingerprint/version
let fresh = parse_inline_tree(&index, 0);
assert_eq!(*cached, fresh);                        // FAILS
```

Run: `cargo test --manifest-path .swarm/scratch/KU-win-011/adv/Cargo.toml --test attack duplicate_definition -- --nocapture`

A second deterministic repro is `whitespace_edit_of_definition_is_served_stale` (append one trailing space to `[a]: /url`): same destination/title, new owning-block content hash. A seeded fuzz biased to definition-preserving edits (`seeded_definition_preserving_edits_keep_cached_tree_equal`) produced **95 cached-vs-fresh tree mismatches in 300 steps** (first at step 1), while every `decorate_block_cached == decorate_block` assertion in the same loop passed.

**Expected vs actual.**
- Expected: after any edit, `*cache.parse_tree(&index, b) == parse_inline_tree(&index, b)` (the seeded test's assertion).
- Actual: the two are equal in `spans`, `nodes`, `links[].text`, `destination` and `title`, but differ in `def_epoch`:
  `Reference { label: "a", destination: "/url", title: None, def_epoch: Some(2230762648571715301) }` (cached) vs `Some(13847155764131744078)` (fresh).

**Fix.** Make the tree cache key cover everything the tree embeds, or stop embedding it:
1. Preferred minimal fix: add an epoch fold to `CacheKey` (e.g. hash `(label, destination, title, epoch)` for every effective definition, or `fingerprint ^ mix(epochs)`), so an attribution change invalidates tree entries. It is conservative (more misses than resolution alone requires) but restores cached == fresh.
2. Or remove `def_epoch` from the stored tree and derive it on demand from `DefinitionMap::epoch(label)` (the normalized label is already stored), so the cached tree no longer carries map identity.
3. Add a regression test with the duplicate-definition removal above; the existing `seeded_interleaving...` test will not find it with its current edit mix.

---

### F-AR-002 - The new seeded interleaving test can never observe a decoration miss (S4, confidence: high)

**Evidence.** `windows/crates/kern-core/src/cache.rs:578-607`: for each block the test calls `cache.parse_tree(&index, block)` first and `decorate_block_cached(...)` immediately after, for the same block, so the decoration lookup is always the hit that the previous line just warmed. It never exercises `decorate_block_cached` across a clear-on-full/eviction or across a cold entry, and it never re-checks `InlineCache::parse` after edits (only `parse_tree`).

**Repro / why it matters.** I ran the missing case: `.swarm/scratch/KU-win-011/adv/tests/attack2.rs::exhaustive_caret_equivalence_with_evictions` decorates every block at every char-boundary caret on three container-heavy documents (quote, list, table, heading, thematic break, image widget, reference definition) with `InlineCache::with_capacity(2)`, so entries are cleared constantly between calls. It passed, so this is a coverage gap, not a bug - but the test as written would not catch a decoration-path regression that only appears on a miss/clear.

**Fix.** Drop the `parse_tree` warm-up in that loop (or alternate blocks / use a capacity smaller than the block count) so `decorate_block_cached` sometimes misses; assert on the misses counter that both cases were exercised.

---

### F-AR-003 - Decoration bench framing: reveal alternation is per document block, and only the warm path is measured (S4, confidence: medium)

**Evidence.**
- `windows/crates/kern-bench/src/bench.rs:135-152`: `reveal_for_block` keys on `block % 2` of the *document* index, and `decorate_sample` runs it over a stratified subset, so the build report's "every other sampled block uses `Reveal::NONE`" is not literally true (e.g. a sample of blocks 3, 7, 12 gets caret, caret, NONE).
- `bench.rs:432-469`: the cache is populated per repetition *before* `Instant::now()`, so `decoration_cache_hit_ms` measures only the hit sweep. The 1.98x is a steady-state re-render ratio; the first frame through the cached path costs a full parse plus the insert and the duplicated span slice, i.e. slightly more than `decoration_uncached_ms`. The report does call it a re-render metric, so this is a framing caveat, not a defect.
- What is right: both decoration metrics use the exact same `(block, reveal)` lists (`bench.rs:405-425` vs `432-458`), the timed sweep fails the run on any miss (`bench.rs:459-464`), warm-up is outside the sample, and the report's numbers reproduce exactly from `.swarm/scratch/KU-win-011/bench.log` (1.216 -> 0.613 ms p50 and 1.237 -> 0.613 ms in the second run).

**Fix.** Either alternate on the sample position (or just document "half the blocks, by document index") and add one sentence that the ratio excludes population cost, or add a cold-cached metric if first-frame cost matters.

---

## What held up

- **Span API compatibility and byte identity.** `InlineCache::parse` still returns `Arc<[InlineSpan]>`, the same Arc on repeated hits, and equals both `parse_inlines` and `tree.spans` for every block probed (`adv/tests/attack.rs::span_view_is_stable_and_matches_the_tree`, plus the pre-existing cache/span tests). The span-only fold and the tree fold share `fold_frames`, and the `collect` flag cannot change frame structure, so the derivation is sound.
- **Cached decoration equivalence.** Exhaustive over every char-boundary caret for every block on three container-heavy documents with a capacity-2 cache (constant clears): `decorate_block_cached == decorate_block` in all cases (`adv/tests/attack2.rs::exhaustive_caret_equivalence_with_evictions`). This includes `None`, both block edges, inside each construct, at marker boundaries and inside an image widget. Given that both entry points share `decorate_block_with_parse` and the live index for block claims, the only cached input is the inline parse, whose resolution content is fully covered by the key.
- **No other cached-vs-fresh divergence.** 8 seeds x 250 random edits (insert/delete/replace, multibyte, multi-block, definition churn) x every block, with `def_epoch` stripped before comparison: zero mismatches in spans, nodes, destinations, titles or link text (`adv/tests/attack2.rs::randomized_differential_without_epoch`). The stale-epoch divergence was the only one ever observed.
- **Invalidation that does work.** Same-length single-block edits miss only the edited block; a multibyte prefix edit (`a` -> `Σ`, same char count) is caught by the byte start; length-changing edits stay correct and conservatively miss the shifted suffix; resolution-changing definition edits invalidate every tree entry because the fingerprint covers label/destination/title exactly.
- **Boundedness, capacity and aliasing.** Capacities 0, 1 and 2 are clamped/bounded (`len <= capacity` after every round), every cached answer still equals the fresh parse after repeated clears, out-of-range blocks return empty results without touching hit/miss counters, and returned `Arc`s stay valid and immutable after eviction.
- **No panics.** No probe (capacity edge cases, out-of-range, evictions, empty documents, carets at every boundary) panicked; `TextBuffer` positions are clamped and `blocks().get` guards the index.
- **Bench harness.** Misses are checked in the decoration cache sweep, warm-up/population is outside the timer, both decoration metrics sample the same blocks, and the reported timings reproduce.

## Verdict

**pass-with-findings.** The unit's central claims - span compatibility, cached decoration equivalence, boundedness, invalidation on resolution changes - hold under adversarial probing. F-AR-001 is a real cached-vs-fresh divergence in `parse_tree`'s `def_epoch` metadata (S3: no wrong destination, title, span or rendered piece; no current consumer reads the epoch), but it falsifies the unit's own `cached tree == fresh parse` assertion and should be fixed or the epoch removed from the cached payload before the equivalence claim is considered complete.
