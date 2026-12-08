# Regression review: KU-win-007 (bounded inline span cache)

- Reviewer: regression-reviewer subagent
- Baseline under protection: `42e648b` (KU-win-006, accepted) for `kern-core` and
  `kern-bench`; earlier accepted behavior from KU-win-003/004/005 reconciliations.
- Inputs: `.swarm/units/KU-win-007/{brief,plan,build/report}.md`,
  `.swarm/units/KU-win-00{5,6}/reconciliation.md`, `windows/crates/kern-core`,
  `windows/crates/kern-bench`.
- Method (read-only on the repo; scratch only under `.swarm/scratch/KU-win-007/`):
  per-path diff of `05d2675` against `42e648b`; per-file `#[test]` count comparison;
  full `cargo test --no-fail-fast` in `windows/`; `cargo fmt --check`;
  `cargo clippy --all-targets -- -D warnings`; two `--runs 3 --warmup 1` benchmark
  runs (JSON and table); one scratch probe crate that compares `InlineCache` hits
  against uncached parses after edits.
- Environment: shared 16-CPU machine, load average 8.9-12.4 during the review;
  benchmark numbers below carry that caveat.

**Verdict: fail** - no regression of KU-win-001/003/004/005/006 behavior and no
weakened test, but the new cache has one deterministic S2 correctness bug
(F-RR-001) that violates AC-2's hit-equivalence guarantee. The two S4 findings
are non-blocking process/coverage issues. The fail is for the new deliverable,
not for earlier behavior: every check that protects the baseline passes.

## Findings

| ID | Severity | Confidence | Finding | Evidence | Expected vs actual |
|---|---|---|---|---|---|
| F-RR-001 | S2 | High | `InlineCache` keys on the block's **char** start while cached `InlineSpan` ranges are absolute **byte** offsets. An edit that keeps the char count but changes the UTF-8 byte length before a cached block (`a` -> `Σ`, an emoji, an IME commit over a plain char) leaves every key field equal - `block_id` survives suffix reuse, `content_hash` is block-local, the definitions fingerprint and parser version are unchanged - so the cache returns stale offsets, possibly out of bounds. | `cache.rs:74` `start: block.range.start`; block ranges are char offsets (`block_index.rs:5`, `TextBuffer` docs) while `InlineSpan::range` is a byte range (`inline.rs:73`) shifted by `buffer.char_to_byte(block.range.start)` (`inline.rs:121`). Scratch probe `.swarm/scratch/KU-win-007/probe` (release): warm `a\n\n*x*\n` -> block 1 `[Emphasis 3..6]`; `apply_edit(0..1, "Σ")` -> block 1 `start_char=3`, `start_byte=4`, cached hit `3..6` vs uncached `4..7`. Reverse `Σ`->`a`: cached `4..7` vs uncached `3..6` (`4..7` is out of bounds of the now 6-byte document). The hit itself proves all key fields matched. The seeded randomized test in `cache.rs` probes one random block per edit and did not flag this; an all-block variant of it found 0 stale hits over 300 random edits, so the delivered test is not a reliable guard. | Expected: a cache hit returns spans identical to an uncached parse (AC-2, `cache.rs` module docs). Actual: stale spans shifted by the prefix byte delta; a consumer that slices the document with them can panic. Fix: key on `index.text_buffer().char_to_byte(block.range.start)` (or store block-relative spans). |
| F-RR-002 | S4 | High | Commit `05d2675` touches paths outside the unit's OWN scope: `wiki/log.md` (the brief lists `wiki/` under DENY) plus `.swarm/program.md` and the unit's `brief.md`/`plan.md`/`reconciliation.md` (OWN lists only `.swarm/units/KU-win-007/build/**`). | `git show --stat 05d2675`: `.swarm/program.md`, `.swarm/units/KU-win-007/{brief,plan,reconciliation}.md`, `wiki/log.md`, `windows/crates/kern-bench/src/bench.rs`, `windows/crates/kern-core/src/{cache.rs,lib.rs}`. | Expected: only OWN paths. Actual: every source change is OWN, but four bookkeeping paths and the wiki event log are outside. No behavior impact: the wiki log entry is mandated by the repo's OKF contract and the bookkeeping matches prior accepted units (KU-win-006 touched the same files). Process deviation only. |
| F-RR-003 | S4 | High | AC-2's "editing one block invalidates only that block" holds only for same-length edits. The delivered test replaces `para two` with `para TWO` (8 chars). Any edit that changes the char count shifts `range.start` of every following block, so all following entries miss; with clear-on-full eviction one inserted character can empty the whole cache. | Probe: 3-block document warmed (3 misses); `apply_edit(0..1, "aa")`; the next sweep over the same 3 blocks records 0 hits / 3 misses (blocks 1 and 2 have shifted starts). Inherent to absolute-offset spans keyed on start; the brief's key design includes the start, so this is a documented-limitation gap, not a regression. | Expected per AC-2 wording: one changed block misses, the others hit. Actual: for length-changing edits the whole suffix misses. Suggest covering it with a test and documenting it (or moving to block-relative spans in the decoration unit). |

## Test-suite comparison

Every suite at HEAD is still present; only additions (no test removed, renamed or
`#[ignore]`d). Per-file `#[test]` counts at `42e648b` and `05d2675` are identical
except `cache.rs` (+4); `bench.rs` keeps its 9 tests and only gained one name in the
`Metric::ALL` assertion.

| Suite | KU-win-006 accepted (42e648b) | Now (05d2675) | Delta |
|---|---|---|---|
| kern-bench unit | 53 | 53 | 0 |
| cli_contract | 7 | 7 | 0 (one load flake, see notes) |
| kern-core lib | 79 | 83 | +4 (`cache`) |
| block_differential | 1 | 1 | 0 |
| fixture_block_index | 1 | 1 | 0 |
| fixture_line_perf | 1 | 1 | 0 |
| incremental_blocks | 12 | 12 | 0 |
| inline_spans | 3 | 3 | 0 |
| randomized_buffer | 3 | 3 | 0 |
| reference_links | 15 | 15 | 0 |
| **Total** | **175** | **179** | **+4, all additive** |

## Benchmark comparison (p50 ms, fixture sha256 `b353c617...364ca`)

Prior column = `.swarm/scratch/KU-win-006/bench-review.json` (closest saved
KU-win-006 run; it predates that unit's final fix round and ran at load ~11).
Build report = KU-win-007 report. This review = `--runs 3 --warmup 1 --json`;
variance gate **FAIL** on `incremental_reparse_ms` (CV 21.1%) and `parse_ms`
(CV 117.2%) under load 12.4, so individual p50s are indicative only.

| Metric | Prior run | Build report | This review | Assessment |
|---|---|---|---|---|
| `rope_build_ms` | 1.0817 | n/r | 1.0121 | comparable (-6.4%) |
| `parse_ms` | 32.4526 | n/r | 67.0574 | **not comparable** (CV 117%, load spike; p95 340 ms) |
| `inline_parse_ms` | 0.4259 | 0.61-0.68 | 0.3792 | comparable workload since KU-win-006; within the load spread |
| `inline_cache_hit_ms` | - | 0.008-0.012 | 0.0067 | new; **56.6x cheaper** than `inline_parse_ms` in the same run (second table run: 0.009 vs 0.440 = 49x). Confirms AC-3 and the report's 50-80x claim; the new metric's own CV is 3.5-6.7% |
| `incremental_reparse_ms` | 0.0536 | n/r | 0.0491 | comparable (-8.4%; CV 21%) |
| `edit_rope_ms` | 0.7190 | n/r | 0.6625 | comparable (-7.9%) |
| `edit_flat_string_incl_utf8_index_ms` | 2513.6359 | n/r | 2321.5310 | comparable (-7.6%) |
| `edit_flat_vec_char_ms` | 248.8690 | n/r | 257.8772 | comparable (+3.6%) |

## Check results

1. **Existing APIs and tests: PASS.** All HEAD exports are preserved; the additions
   are `pub mod cache` and the re-exports `InlineCache`/`INLINE_PARSER_VERSION`
   (`lib.rs`). No signature changed, no dependency added (`Cargo.toml`/`Cargo.lock`
   untouched). 179 tests, 0 failures on the `--no-fail-fast` run; no test weakened
   (the only edited test asserts one more metric name).
2. **Inline spans of previous documents unchanged: PASS.** `inline.rs`,
   `block_index.rs`, `definitions.rs`, `buffer.rs`, `parser.rs` and every prior
   test file are byte-identical to `42e648b` (`git diff --stat` is empty); nothing
   existing calls the cache. `inline_spans` 3/3 (golden documents, 2,000-string
   fuzz, fixture slices - tiling oracle) and `reference_links` 15/15 (incl. the
   seeded whole-document differential) pass.
3. **Block incremental invariant: PASS.** `block_index.rs` is untouched;
   `incremental_blocks` 12/12, `block_differential` 1/1, `fixture_block_index`
   1/1 pass.
4. **Harness: PASS.** Only `windows/crates/kern-bench/src/bench.rs` changed;
   `main.rs`, `cli.rs`, `env.rs`, `gate.rs`, `metrics.rs`, `report.rs` are
   untouched. `SCHEMA_VERSION` is still 2, the seven existing metric names are
   byte-identical, and `inline_cache_hit_ms` is in `Metric::ALL`, in the JSON
   `metrics`/`batch_repetitions` maps, and in the human table (verified in a run).
5. **Numbers comparable: PASS with load caveat.** The machine was not quiet
   (load 8.9-12.4), so only same-run ratios are trustworthy: every pre-existing
   metric is within the observed load-induced spread except `parse_ms`, and the
   cache hit is 49-57x cheaper than an inline parse. See the table above.
6. **Scope: FAIL (S4 only).** Every source path in `05d2675` is OWN
   (`kern-core/src/{cache.rs,lib.rs}`, `kern-bench/src/bench.rs`); no `main.rs`,
   no manifest, no fixture change. But the commit also contains `wiki/log.md`
   (DENY per the brief) and `.swarm` bookkeeping outside the listed OWN paths -
   see F-RR-002.

## Notes (not findings)

- `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` exit 0.
- `cli_contract` failed once in the first full run
  (`json_combines_with_save_and_compare_baseline`, compare exit 1 under load) and
  passed 7/7 in the `--no-fail-fast` rerun. The test file is unchanged by this
  unit and the flake is documented in the KU-win-004/005/006 reviews.
- Schema v2 is unchanged, but adding a metric means a baseline saved by the
  previous 7-metric harness is rejected by `validate_baseline`
  ("baseline has no metric `inline_cache_hit_ms`"). No baseline is stored in
  the repo, so nothing in-tree breaks; external baselines must be re-saved.
- The bench's warmed-cache workload shares one cache between two different
  `BlockIndex` instances; a cross-index key collision would silently reuse one
  index's spans for the other. It only affects the metric (the spans are not
  validated there), and the byte-start bug above is the same identity problem.
- Scratch artifacts: `.swarm/scratch/KU-win-007/{cargo-test*.log, bench-*, probe/}`.
