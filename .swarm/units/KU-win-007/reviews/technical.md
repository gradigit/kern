# Technical review - KU-win-007 (bounded inline span cache)

Reviewer role: technical reviewer (read-only on source; scratch work under
`.swarm/scratch/KU-win-007/`). I did not read the concurrent adversarial/regression
reviews so this one stays independent.

Scope reviewed:
- `windows/crates/kern-core/src/{cache.rs,inline.rs,block_index.rs,definitions.rs,lib.rs,rng.rs}`
- `windows/crates/kern-bench/src/bench.rs`
- `.swarm/units/KU-win-007/{brief.md,plan.md,reconciliation.md,build/report.md}`

Severity scale used here (matching the repo's earlier reviews): **S1** = must fix
before the unit is accepted (incorrectness, crash, broken acceptance criterion);
**S2** = should fix before the cache is trusted by a consumer; **S3** = should fix
soon / follow-up; **S4** = nit. Every finding has a confidence and file:line
evidence.

## Verdict

**FAIL** - the cache is structurally well designed (right API shape, right
invalidation inputs in spirit, honest report), but the key is incomplete: it stores
the block's **char** start offset while spans are **byte** offsets, so a
same-char-count edit with a different UTF-8 byte length before a block makes the
cache return stale spans (reproduced; the stale range can be out of bounds, so
`&document[span.range]` would panic). This is F-TR-001 (S1). The fix is small
(key on `char_to_byte(block.range.start)`), and the remaining findings are
effectiveness, coverage and bench/API follow-ups. The no-review/provisional note
in the report is honest and correctly scoped; this review should replace it.

## Findings

### F-TR-001 - Cache key records the block's char start, but spans are byte offsets: stale spans after a same-char-length multibyte prefix edit

- Severity: **S1** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/src/cache.rs:22-29` - `CacheKey { block_id, content_hash, start: usize, definitions, parser }`.
  - `windows/crates/kern-core/src/cache.rs:71-77` - `start: block.range.start`; `block.range` is a **char** range (`windows/crates/kern-core/src/block_index.rs:1-7,97`, "char offsets, matching `TextBuffer`'s addressing").
  - `windows/crates/kern-core/src/inline.rs:119-122` - spans are absolute **byte** offsets: `start_byte = buffer.char_to_byte(block.range.start)`, then every span range is shifted by `start_byte`.
  - `windows/crates/kern-core/src/cache.rs:31-38` - docs claim entries are keyed by "exactly those inputs" / "Everything a cached span list depends on".
  - Reproduced with a scratch crate at `.swarm/scratch/KU-win-007/probe/`:
    ```rust
    let mut index = BlockIndex::new("é\n\npara *x*"); // no trailing newline
    let mut cache = InlineCache::with_capacity(8);
    let before = cache.parse(&index, 1);   // 9..12
    index.apply_edit(0..1, "a");           // same char count, one byte shorter
    let after = cache.parse(&index, 1);    // HIT, still 9..12
    let truth = parse_inlines(&index, 1);  // 8..11
    // after[0].range == 9..12 but the document is 11 bytes: &text[range] panics
    ```
    The block keeps its id and char start (suffix ids are preserved and `delta == 0` in `block_index.rs:338-342`), its content hash is unchanged, and the definitions fingerprint is unchanged, so the key is identical while the byte start moved by one.
  - Same root cause across documents: with one cache, parsing block 1 of `"é\n\npara *em* and \`code\`\n"` and then of `"a\n\npara *em* and \`code\`\n"` returns the first document's `[9..13, 18..24]` instead of `[8..12, 17..23]`.
- Expected: the key identifies the exact inputs of span generation - block source, **byte start**, definitions resolution identity, parser version - or spans are stored relative to the block and rebased on return. `block_id` is not needed for correctness once the byte start is present.
- Actual: the char start plus content hash cannot distinguish prefixes that differ in byte length but not char length; the cache silently returns ranges belonging to the previous document revision (or another document).
- Fix: store `start_byte: index.text_buffer().char_to_byte(block.range.start)` in the key (rename `start` to `start_byte`), update the `CacheKey`/module docs, and add a deterministic regression test (multibyte prefix, equal char count). Optionally pass the already-computed byte start into the parser to avoid computing `char_to_byte` twice on a miss.

### F-TR-002 - Length-changing edits invalidate every following block, contradicting "only changed blocks miss"; the AC-2 test cannot observe it

- Severity: **S3** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/src/cache.rs:74` - `start` is part of the key.
  - `windows/crates/kern-core/src/block_index.rs:338-342` - after an edit, every converged suffix block is kept but its range is shifted by `delta`.
  - `windows/crates/kern-core/src/cache.rs:136-152` - the "editing one block invalidates only that block" test replaces `"para one"` with `"para TWO"` (equal char length) in the **last** block, so no following block exists and no start shifts.
  - `.swarm/units/KU-win-007/brief.md:4,22` - objective "only changed blocks ... miss" and AC-2 "miss count grows by one, other blocks hit".
  - Reproduced: warm 3 blocks of `"aaa\n\nbbb *x*\n\nccc *y*\n"`, then `apply_edit(0..3, "aaaa")`, then parse all 3: **0 hits, 3 misses** (blocks 1 and 2 are unchanged in content but their start shifted by one).
- Expected: per the brief, editing block 0 leaves blocks 1 and 2 hitting (or the brief/report states the suffix-invalidation limitation explicitly).
- Actual: any edit that changes the document length invalidates the whole suffix. That is safe and documented indirectly ("a moved block ... miss", `cache.rs:31-38`), but it is not the claimed property, and the report/reconciliation mark AC-2 complete without mentioning it.
- Fix: either (a) store spans relative to the block start and rebase on hit (drop `start` from the key, keep the cached start in the entry), or (b) keep the absolute design and correct the brief/AC evidence, documenting that a length-changing edit invalidates the suffix. Add a test that edits a **middle** block with a length change and asserts the exact hit/miss counts.

### F-TR-003 - The first inline parse after every edit rebuilds the whole document's definition map

- Severity: **S3** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/src/block_index.rs:344-345` - every `apply_edit` calls `self.definitions.take()`.
  - `windows/crates/kern-core/src/definitions.rs:126-129` - `from_index` copies the whole document to a `String` and runs a full `pulldown-cmark` parse.
  - `windows/crates/kern-core/src/cache.rs:75` - `parse` reads `index.definitions().fingerprint()`, so the first cache call after an edit triggers that rebuild.
  - `windows/crates/kern-bench/src/bench.rs:317-344` - the cache-hit metric warms the cache and times only hits; there is no edit between warm-up and measurement, so the rebuild is not in the reported 50-80x.
- Expected: the cache should make the first re-render after a small edit cheap for unchanged blocks.
- Actual: it pays O(document) work (string copy + full Markdown parse) once per revision, independent of edit size, before any block lookup can happen. This is inherited from KU-win-006 rather than introduced here, but it caps the cache's value on the typing path and is invisible in the bench.
- Fix: add a "first sweep after edit" bench metric so the cost is visible; document the interaction in `cache.rs`; longer term, compute the fingerprint incrementally (e.g. only re-scan definition-bearing blocks) or patch the map instead of dropping it.

### F-TR-004 - Cache tests miss the interesting invalidation matrix; the randomized test is weak

- Severity: **S3** - Confidence: **high**
- Evidence (`windows/crates/kern-core/src/cache.rs:118-196`):
  - `:136-152` edits only the last block with an equal-length replacement (see F-TR-002).
  - `:154-168` covers a definition **change** but not addition, removal, or a shadowed duplicate whose effective resolution does not change.
  - `:170-196` probes **one random block** per edit (`:190-193`) and never asserts that any hit occurred, so it would pass for a cache that never hits; it did not catch F-TR-001 or F-TR-002.
  - No coverage for: multi-block edit ranges, capacity 1 / empty cache, out-of-range block, one cache used across documents, or a parser-version change.
- Expected: the tests pin the cache contract - every block's cached spans equal the uncached parse after each edit, and the hit/miss pattern matches the documented invalidation rules.
- Actual: the suite proves the happy path on a narrow edit shape; the risky key/invalidation interactions are untested.
- Fix: in the randomized test, compare **all** blocks after each edit (not one), assert `hits + misses` accounting and expected hits for untouched prefix blocks; add deterministic regressions for the multibyte-prefix edit (F-TR-001), a middle-block length-changing edit (F-TR-002), definition removal/addition, a multi-block edit, and `with_capacity(1)`.

### F-TR-005 - Clear-on-full is a hit-rate cliff, and the bound is entry count, not memory

- Severity: **S4** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/src/cache.rs:85-88` - on insert at capacity, the entire map is cleared.
  - `windows/crates/kern-core/src/cache.rs:40-45,103-105` - `max_entries` bounds entries; each entry's `Arc<[InlineSpan]>` is unbounded in size.
  - `.swarm/units/KU-win-007/brief.md:10-12` - eviction policy is an explicit non-goal, so this is a known trade-off, not a violation.
- Expected: a bounded cache whose hit rate degrades gracefully when the working set exceeds capacity.
- Actual: for a sequential sweep of N blocks with N > C, every C inserts clear the map, so repeated sweeps get near-zero hits (the bench samples only 200 blocks into a capacity-sized cache, so it never exercises this). One very large block can also exceed any sane memory budget while staying at one entry.
- Fix: no change required for v1 given the non-goal, but measure a real >4096-block sweep before relying on the default, document the cliff, and consider a clock/LRU policy or a span/byte budget later. `with_capacity` (`:55-62`) does not reserve, which is fine but misleadingly named.

### F-TR-006 - Miss path pays an extra allocation and copy; out-of-range parses allocate an empty Arc; default SipHash on the hit path

- Severity: **S4** - Confidence: **high**
- Evidence:
  - `windows/crates/kern-core/src/cache.rs:83-84` - `parse_inlines_with(...).into()` where the target is `Arc<[InlineSpan]>`: `Vec<T> -> Arc<[T]>` allocates a new Arc buffer and copies the spans (the Vec allocation cannot be reused).
  - `windows/crates/kern-core/src/cache.rs:68-70` - an out-of-range block index builds `Arc::from(Vec::new())` on every call.
  - `windows/crates/kern-core/src/cache.rs:41` - default `HashMap` hasher (SipHash) over a 34-byte key per lookup.
- Expected: a miss costs one span buffer; a hit costs one hash lookup + refcount increment.
- Actual: measured hit is ~10 us for ~206 blocks (~50 ns/block, reproduced below), which is fine, but the miss path does an avoidable copy and the empty path an avoidable allocation.
- Fix: consider `Arc<Vec<InlineSpan>>` (no copy on miss) or returning `Vec` on miss; use a shared static empty `Arc<[InlineSpan]>`; if profiling ever shows hash cost, a faster hasher is a local change. None of this blocks.

### F-TR-007 - Minor API ergonomics: `with_capacity` does not reserve, no clear/reset, no per-call hit signal, out-of-range calls are uncounted

- Severity: **S4** - Confidence: **high**
- Evidence: `windows/crates/kern-core/src/cache.rs:54-62` (`with_capacity` only sets `max_entries`), `:92-115` (len/is_empty/capacity/hits/misses; no clear or reset), `:67-70` (out-of-range returns before touching counters), `:67` (returns only the spans).
- Expected: names and API match behaviour; a consumer can drop or reset entries and tell a hit from a miss without diffing counters.
- Actual: `capacity()` means "max entries", not allocated capacity; counters are cumulative forever; a caller must snapshot counters to detect a hit.
- Fix: rename to `with_max_entries`/`max_entries`, add `clear()`/`reset_stats()`, optionally return `(Arc<[InlineSpan]>, bool)` or a small outcome struct, and count or document out-of-range calls.
- Note: `parse(&mut self)` is the right shape for the single-owner UI thread, and returning an owned `Arc<[InlineSpan]>` (rather than a borrowed slice) is right because a caller can hold spans across further cache calls while sweeping blocks. Keep both.

### F-TR-008 - Bench measures only the all-hit path; no cold or post-edit sweep, and one cache is shared between two documents

- Severity: **S4** - Confidence: **high**
- Evidence: `windows/crates/kern-bench/src/bench.rs:317-344`; warm-up at `:320-328` happens inside the `timed_batch` closure but before `Instant::now()` at `:329`, so it is correctly excluded from the measured duration. The measured loop reuses entries warmed from `self.reparse_index` and `reference_index` in the same cache (`:331-336`).
- Expected: a cached-vs-uncached comparison that also shows the realistic mixed case (after an edit: one miss, the rest hits, plus the F-TR-003 definition rebuild).
- Actual: `inline_cache_hit_ms` is a pure hit-path number; `inline_parse_ms` is the uncached path without cache miss overhead; there is no cold-cache insertion metric and no post-edit metric. Sharing one cache across two indexes is only safe because the definitions fingerprints differ (and is unsafe in general under F-TR-001).
- Fix: keep the hit metric (the warm-up placement is right), add a cold sweep (all misses) and a post-edit sweep metric, or document that `inline_cache_hit_ms` is hit-path-only. The reported ~64x hit ratio reproduced here (0.010 ms vs 0.636 ms) is real but is the best case.

### F-TR-009 - `INLINE_PARSER_VERSION` is manual and unlinked from the actual parser

- Severity: **S4** - Confidence: **medium**
- Evidence: `windows/crates/kern-core/src/cache.rs:15-19` - a hand-bumped `u16`; `windows/crates/kern-core/src/parser.rs` holds `GFM_OPTIONS`; the pulldown-cmark dependency is pinned in `windows/Cargo.toml`.
- Expected: a parser behaviour change (dependency bump, option change, algorithm edit) forces cached entries from the old behaviour to be unreachable.
- Actual: nothing forces the bump; a pulldown-cmark upgrade that changes span output silently reuses old entries (the inline tests would need expected outputs updated, but updating them does not bump the version).
- Fix: add a golden span-output hash test over a fixed corpus so a behaviour change fails loudly next to the version constant, and document "bump on any pulldown-cmark/GFM option change" in the constant's doc. (The key does include the version, so this is process, not mechanism.)

### F-TR-010 - Commit scope vs AC-5: `wiki/log.md` and `.swarm/program.md` are outside the brief's OWN scope

- Severity: **S4** - Confidence: **high**
- Evidence: `git show --stat 05d2675` lists `.swarm/program.md` and `wiki/log.md` in addition to the unit files and `windows/` changes; `.swarm/units/KU-win-007/brief.md:14-16` owns only `windows/...`, `.swarm/units/KU-win-007/build/**` and denies `wiki/`; `.swarm/units/KU-win-007/reconciliation.md:9` marks AC-5 complete.
- Expected: AC-5 as written - no file outside OWN scope.
- Actual: two process-bookkeeping files were touched. They are not code and the wiki log entry is arguably mandated by the repo's OKF contract, but the AC claim is literally inaccurate.
- Fix: record the exception in the reconciliation (or amend the brief's scope to permit the mandated wiki/program bookkeeping) rather than claiming strict AC-5 compliance.

## Strengths

- The invalidation reasoning is conceptually right: content hash + position + document-wide definitions fingerprint + parser version are exactly the categories a span cache depends on, and `DefinitionMap::fingerprint` is the correct identity for reference resolution (it excludes block attribution and shadowed duplicates that cannot change what resolves, `definitions.rs:211-225`).
- `Arc<[InlineSpan]>` is a good return type for the future decoration layer: cheap clones on hit, spans survive further cache calls, and `&mut self` keeps the cache single-owner and honest about its counters for the UI thread.
- The cache is a clean additive module with a documented `Default` (4096), an explicit `INLINE_PARSER_VERSION`, and no `unsafe` (`kern-core` is `#![forbid(unsafe_code)]`).
- Boundedness is enforced in one place and is correct for the entry-count contract: after an insert the map never exceeds `max_entries`.
- Tests cover the basic contract (hit equivalence, last-block edit, definition change, 300-step randomized unicode edit with boundedness); the randomized test does exercise multibyte text and clear-on-full.
- Bench integration is a real metric in the shared harness (`Metric::InlineCacheHit` included in `Metric::ALL`, name-uniqueness test updated), the warm-up is correctly outside the measured timer, and the reference-link section is warmed in the same set as the uncached metric so the two are comparable.
- The build report is honest about the important limitations: no independent review, load-affected numbers, variance gate failing, clear-on-full instead of LRU. The provisional/no-review note is accurate and appropriately cautious - the only overstatement is the AC completeness, not the status caveat.
- The 64x hit-path speedup reproduces (0.010 ms vs 0.636 ms for the same ~206-block set), so the cache does what it claims on the all-hit path.

## Verification performed

All commands from `~/Projects/kern/windows` unless noted; scratch in `.swarm/scratch/KU-win-007/`.

- `cargo test -p kern-core` -> 83 unit tests pass, plus integration suites 1+1+12+3+3+15 pass, 0 failures (includes the 4 cache tests).
- `cargo clippy -p kern-core --all-targets -- -D warnings` -> clean.
- `cargo fmt --check -p kern-core` -> clean.
- `cargo run --release -p kern-bench -- --runs 1 --warmup 0` ->
  `inline_cache_hit_ms` 0.010 ms vs `inline_parse_ms` 0.636 ms on the 3.8 MB fixture;
  `variance_gate = FAIL` (n=1 < min_runs=3), `edit_equivalence = ok`. This confirms AC-3's direction and the report's diagnostic-only caveat; I did not re-run the multi-run bench because the report already discloses the load-affected variance gate.
- Scratch probe (`.swarm/scratch/KU-win-007/probe/`, a separate crate depending on `kern-core` by path) reproduced: stale spans after a multibyte-prefix edit (F-TR-001), an out-of-bounds stale range on a document without a trailing newline (F-TR-001), a cross-document false hit (F-TR-001), and 0 hits / 3 misses after a length-changing edit of the first of three blocks (F-TR-002).
