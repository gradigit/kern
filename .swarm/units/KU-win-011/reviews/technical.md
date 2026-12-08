# KU-win-011 technical review

- Unit: KU-win-011 - cache the full `InlineParse` + cached decoration entry point
- Tree: working tree at `e9d61f7` plus the KU-win-011 changes
- Verdict: **Accept with minor issues** - the rendered-output path is correct, but the cache can serve a tree that is not equal to a fresh parse (F-TR-001); fix or document that before merging.

## Findings

### F-TR-001 - Low - `def_epoch` is not part of `CacheKey`, so a `parse_tree` hit can differ from `parse_inline_tree`

- Severity: Low
- Confidence: High (reproduced)
- Evidence:
  - `windows/crates/kern-core/src/cache.rs:33-40` - `CacheKey` is `(block_id, content_hash, start_byte, definitions, parser)`.
  - `windows/crates/kern-core/src/cache.rs:134-142` - the definitions component is only `DefinitionMap::fingerprint()`.
  - `windows/crates/kern-core/src/definitions.rs:88-101` - the epoch is documented to change on "an edit to the definition, to its owning block, the removal of an earlier duplicate that makes another definition effective (even an identical one, whose block id differs)".
  - `windows/crates/kern-core/src/definitions.rs:279-297` - `definition_epoch` hashes the label, destination, title **and the owning block's id and content hash**.
  - `windows/crates/kern-core/src/inline.rs:147-156` and `:786-797` (line 795) - the epoch is stored in the cached `InlineParse` as `LinkTarget::Reference::def_epoch`.
- Expected: a hit returns a parse equal to `parse_inline_tree` (stated at `cache.rs:120-129` and asserted by `cache::tests::hit_returns_the_identical_tree` / `seeded_interleaving_...`).
- Actual: when the effective definition's epoch changes but the map fingerprint does not, the key is unchanged and the cached tree keeps the old epoch. Reproduced with `.swarm/scratch/KU-win-011/epoch-probe`:
  - document `[a]: /x\n[a]: /x\n\nuse [a]\n`, then replace the first definition line with seven spaces (same length);
  - fingerprint before/after is the same (`219dfd4b5c97f499`), `epoch(a)` changes `8241753872315919459 -> 2620196596437160856`;
  - `cache.parse_tree` on the use block returns `def_epoch: Some(8241753872315919459)`, a fresh `parse_inline_tree` returns `Some(2620196596437160856)`.
  - Decoration is unaffected (it never reads `def_epoch`), which is why all cached-vs-uncached decoration tests still pass; the bench's zero-miss check cannot catch a false hit either.
- Why Low: only a version tag is stale; spans, nodes, destinations, titles and decoration are correct. Why not lower: the epoch exists precisely so caches can detect target changes, and this cache silently defeats that.
- Fix: include the effective definitions' epochs in the key (e.g. hash `(normalized label, epoch)` pairs in map order and combine with the existing fingerprint), or explicitly document that cached trees may carry a stale `def_epoch`. Add the duplicate-unshadowing scenario above as a regression test.

### F-TR-002 - Nit - The decoration benchmark samples one caret per block, never the multi-caret use it advertises

- Severity: Nit
- Confidence: High
- Evidence:
  - `windows/crates/kern-bench/src/bench.rs:135-152` - `decorate_sample`/`reveal_for_block` produce exactly one reveal per block: `Reveal::NONE` for even block indices, a caret at the block's first byte for odd ones.
  - `windows/crates/kern-core/src/decoration.rs:306-316` - the cached API is documented for "a renderer walking the viewport, or the same block at several carets".
  - `windows/crates/kern-core/src/decoration.rs:993-1019` - a revealed image is re-partitioned from one widget into several source pieces, so interior carets are not cost-equivalent to a block-start caret.
- Expected: the metric representative of repeated decoration of one block at several carets.
- Actual: each block is decorated once per sweep, and a block-start caret is usually before the inline content of container-prefixed blocks; the repeated-caret and interior-caret cost is unmeasured. This does not undermine the ~2x result, but the metric's coverage is narrower than the doc's motivation.
- Fix: sample two or three reveals per block (none, construct edge, random interior) or state the single-caret limitation next to the metric.

### F-TR-003 - Nit - The cold `parse` cost regression is documented but not quantified

- Severity: Nit
- Confidence: High (measured)
- Evidence:
  - `windows/crates/kern-core/src/cache.rs:147-152` - a miss now runs the tree fold (`parse_inline_tree_with`) for every entry, including span-only callers.
  - `windows/crates/kern-bench/src/bench.rs:338-356` - `inline_parse_ms` still measures the span-only fold (`parse_inlines_with`), and `inline_cache_hit_ms` measures only hits, so the new cold `parse` cost has no metric.
  - `.swarm/units/KU-win-011/build/report.md:106` acknowledges the change without a number.
- Expected: the "one parse serves both APIs" trade-off is either measured or quantified in the report.
- Actual: measured on the full fixture (27,096 blocks, release) in `.swarm/scratch/KU-win-011/epoch-probe/src/bin/parse_cost.rs`: span-only fold 46.54 ms/sweep vs tree fold 55.97 ms/sweep, **1.20x**. A span-only caller now pays ~20% more on a cold cache.
- Fix: add a cold-cache sweep metric, or record the measured ratio in the report's limitations.

## Notes (not findings)

- `.swarm/program.md` is modified in the working tree (`KU-win-011 | ... | in progress`) although `report.md:3` says no files outside OWN scope changed. This looks like orchestrator bookkeeping rather than a build artifact; ownership should be confirmed instead of attributed to the unit.
- `report.md:97` cites a second run as `1.210 ms -> 0.615 ms`; the retained logs show `1.237 -> 0.613` (`bench.log:26-27`) and `1.231 -> 0.617` (`bench-review.log:7-8`). The ~2x conclusion reproduces on every run, but the cited numbers are not traceable to a saved log.
- `windows/crates/kern-core/src/decoration.rs:77-83` still says the decoration walk is "cheap until measured otherwise"; this unit measured it at ~0.6 ms per sweep, roughly half of uncached decoration, so the doc could now state that split.

## Strengths

- **Equivalence by construction.** `decorate_block` and `decorate_block_cached` share `decorate_block_with_parse` (`decoration.rs:291-352`), so caret/reveal handling, block claims, widget subtraction and overlay cannot diverge between the cached and uncached entry points; the range/empty-block early returns are identical too.
- **One entry, both APIs.** `CacheEntry { tree, spans }` serves `parse_tree` and the pre-tree `parse` from the same lookup; a hit returns the identical `Arc` (`cache.rs:107-129`), the span view is stored rather than re-derived, and the byte-start key (not char start) is preserved with the multibyte regression test.
- **Strong randomized tests.** `seeded_interleaving_of_edits_carets_and_cached_decoration` (`cache.rs:533-624`) interleaves in-block, multi-block and definition add/remove edits with random char-boundary carets, asserts deep tree equality against a fresh parse and exact decoration equality per block and step, and guards against vacuity (marker-hiding decorations, cache hits, check counts). The integration test additionally compares cached vs uncached over the fixture and 40 seeded documents at five carets per block.
- **Benchmark discipline.** Both decoration metrics use the exact same `(block, reveal)` list, cache population happens outside the timer, and the timed sweep must record zero misses - enforced in `run_once` and pinned by `decoration_cache_hit_sweep_records_no_misses`. I reproduced the headline numbers (`cargo run --release -p kern-bench -- --runs 1 --warmup 0`): `decoration_cache_hit_ms` 0.608 vs `decoration_uncached_ms` 1.221, ~2.0x, consistent with the report's 1.98x and low variance. The cache is therefore worthwhile: parse and decoration walk are comparable halves of the uncached cost.
- **Honest limitations and open questions.** The report explicitly lists the duplicated span vector, the colder `parse` miss path, absolute-range suffix misses, the still-uncached caret-dependent piece list, and asks the right follow-ups (drop the duplicate span slice vs keep O(1) span hits; block-relative ranges; whether a piece cache is justified).

## Verification performed

- `cargo test -p kern-core`: all suites pass (131 lib, 23 block_decoration, 1 block_differential, 8 decoration, 1 fixture_block_index, 1 fixture_line_perf, 12 incremental_blocks, 3 inline_spans, 3 randomized_buffer, 15 reference_links, 2 spec_conformance + 1 ignored, doc-tests).
- `cargo test -p kern-bench --bin kern-bench decoration`: pass.
- `cargo clippy --workspace --all-targets -- -D warnings`: clean.
- `cargo fmt --all -- --check`: clean.
- Release bench (1 run, no warmup) reproduced the decoration split; the 5-run and 3-run logs in `.swarm/scratch/KU-win-011/` were also checked against the report.

## Verdict

**Accept with minor issues.** The design is right (one cached `InlineParse`, O(1) span view, shared decoration body), the tests are the strongest part of the unit, and the benchmark claim reproduces. F-TR-001 is the only correctness gap: the key omits definition epochs, so `parse_tree` can return a tree whose `def_epoch` disagrees with a fresh parse. It does not affect rendered output today, but it contradicts the cache's stated equality invariant and the epoch's purpose; either key the epochs or document the staleness, and add the unshadowing regression. F-TR-002 and F-TR-003 are measurement/documentation nits.
