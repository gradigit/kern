# KU-win-011 regression review

- Unit: KU-win-011 - cache the full `InlineParse` + cached decoration entry point
- Baseline: HEAD `e9d61f7` (KU-win-010 accepted); the unit's changes are an uncommitted working-tree diff
- Reviewed: 2026-12-08
- Method: full `cargo test` on the working tree; an independent HEAD-vs-worktree A/B dump of `InlineCache::parse` and `decorate_block`; `cargo mutants --list`; an independent release bench run. Scratch: `.swarm/scratch/KU-win-011/` (A/B trees under `ab/`, logs at the repo root of that directory).

## Findings

### F-RR-001 - `.swarm/program.md` modified outside the brief's OWN scope

- Severity: S4 (informational)
- Confidence: high
- Evidence: `git status --porcelain` / `git diff --stat` list `.swarm/program.md` (+2/-1): it records KU-win-010 as accepted at `e9d61f7` and KU-win-011 as in progress. The brief's OWN list is `windows/crates/kern-core/**`, `windows/crates/kern-bench/src/bench.rs`, `windows/crates/kern-bench/src/main.rs`, `.swarm/units/KU-win-011/build/**`.
- Expected: only OWN paths modified.
- Actual: one orchestrator-bookkeeping file outside OWN. No source file outside OWN is touched. This is the same exception KU-win-007 recorded and KU-win-010's reconciliation classified as orchestrator bookkeeping, not builder code.
- Recommendation: no action beyond recording it; keep it out of any claim that scope was exactly OWN.

### F-RR-002 - Cold-miss cost of `InlineCache::parse` rises ~26% (tree is built on a miss)

- Severity: S4 (informational)
- Confidence: high
- Evidence: HEAD's `parse` miss path ran the span-only fold (`parse_inlines_with`); the new shared `entry()` runs the tree fold (`parse_inline_tree_with`) and derives spans from it. Measured on the 3.79 MB fixture in release, min of 5 passes over all 27,096 blocks: span-only fold 0.0405 s vs tree fold 0.0510 s (ratio 1.26). Hit cost is unchanged (`inline_cache_hit_ms` p50 0.036 ms, same as before). The build report documents this limitation.
- Expected: span-only callers pay only span-fold cost on a miss.
- Actual: they pay tree-fold cost (~1.26x) on a miss, because one entry now serves both APIs. Hits are unaffected and the tree is what the new decoration entry point needs, so this is an accepted trade-off rather than a defect.

## Comparison table

| # | Check | Baseline (HEAD `e9d61f7`) | Current (working tree) | Result |
|---|---|---|---|---|
| 1a | `InlineCache::parse` signature | `fn parse(&mut self, &BlockIndex, usize) -> Arc<[InlineSpan]>` | identical | pass |
| 1b | `parse` span output | span-only fold | tree-derived spans | byte-identical (see below) |
| 1c | Previous cache tests | 7 tests | 7 unchanged + 5 new = 12 | pass, none removed or weakened |
| 2 | `decorate_block` output | refactored body | shared `decorate_block_with_parse` | A/B identical |
| 3a | Reference links | 15 tests | 15 pass | pass |
| 3b | Block incremental | 12 tests | 12 pass | pass |
| 3c | Spec conformance | 2 pass + 1 ignored (golden regen) | same | pass |
| 3d | Mutation config | `windows/mutants.toml` | unchanged; `cargo mutants --list --config mutants.toml` exits 0 | pass (config only; campaign not run) |
| 4a | Harness files touched | - | only `kern-bench/src/bench.rs` (`main.rs` untouched) | pass |
| 4b | Schema | `SCHEMA_VERSION = 2` (`report.rs` unchanged) | 2 (JSON `"schema_version": 2`) | pass |
| 4c | Existing metric names | 8 names | same 8, unchanged order relative to each other; +2 new | pass |
| 4d | New metrics in table and JSON | - | `decoration_uncached_ms`, `decoration_cache_hit_ms` present in the table (it iterates the metrics map) and in `--json` output | pass |
| 5 | Bench numbers | builder runs: 1.216 -> 0.613 ms, 1.237 -> 0.613 ms | reviewer run: 1.231 -> 0.617 ms (2.00x) | pass (comparable) |
| 6 | Scope | - | 5 OWN files + `.swarm/program.md` + untracked `.swarm/units/KU-win-011/` | F-RR-001 |

Bench detail (p50 ms):

| Metric | Builder run 1 | Builder run 2 | Reviewer run (load 12-13) |
|---|---|---|---|
| `decoration_cache_hit_ms` | 0.613 | 0.613 | 0.617 |
| `decoration_uncached_ms` | 1.216 | 1.237 | 1.231 |
| ratio | 1.98x | 1.97x | 2.00x |
| `inline_cache_hit_ms` | 0.036 | 0.036 | 0.036 |
| `inline_parse_ms` | 0.449 | 0.477 | 0.448 |
| `parse_ms` | 32.804 | 32.853 | 32.222 |

## Evidence detail

### A/B against HEAD (checks 1 and 2)

A scratch integration test (`tests/ab_dump.rs`, present only in copies under `.swarm/scratch/KU-win-011/ab/`) runs:
the 3.79 MB fixture plus 20 seeded generated documents; for every block, two `InlineCache::parse` passes with
hit/miss/len/capacity accounting, and `decorate_block` at four reveals (none, block start, block midpoint, block
end). Spans are dumped in full; decoration is dumped as piece count + FNV-1a hash of the full debug rendering
(full debug text for the generated documents).

- HEAD dump: 169,328 lines, sha256 `e5b38d15b15b4eec6dd747332d124ee821ac52e4b17e2f1b0042295f853b2574`
- Current dump: identical, sha256 `e5b38d15b15b4eec6dd747332d124ee821ac52e4b17e2f1b0042295f853b2574`
- `cmp`: identical. The in-test assertion `cache.parse == parse_inlines` holds on both sides.

This pins span byte-identity and uncached decoration equality over the whole fixture, not just the unit's own tests.

### Full test suite

`cd windows && cargo test` -> exit 0. All suites pass: kern-bench lib 55, cli_contract 7, kern-core lib 131,
block_decoration 23, block_differential 1, decoration 8, fixture_block_index 1, fixture_line_perf 1,
incremental_blocks 12, inline_spans 3, randomized_buffer 3, reference_links 15, spec_conformance 2 (1 ignored
golden regeneration), doc-tests 0. Log: `.swarm/scratch/KU-win-011/full-test-review.log`.

The cache diff contains no removed test lines (checked line-by-line); the only pre-existing test code touched is the
import line. The new tests are: `hit_returns_the_identical_tree`,
`span_api_stays_a_compatible_view_of_the_tree`,
`editing_one_block_invalidates_only_that_block_for_the_tree`,
`changing_a_definition_invalidates_every_tree_entry`, and
`seeded_interleaving_of_edits_carets_and_cached_decoration` (120 steps with non-vacuity guards), plus the
`cached_decoration_matches_uncached_on_fixture_and_generated_documents` integration test.

### Harness

`kern-bench/src/main.rs`, `report.rs`, `gate.rs`, `metrics.rs` and `cli.rs` are untouched; only `bench.rs` changed.
The expected-names test was extended to the 10-name list; `decoration_cache_hit_sweep_records_no_misses` checks the
warmed decoration sweep records zero misses and samples the same blocks as the span sweep. A reviewer `--runs 3`
run passed the variance gate (max CV 3.0%) and edit equivalence; a `--runs 1 --json` run confirmed both metric keys
and `schema_version: 2` in JSON (exit 1 only because one run cannot pass the variance gate).

## Notes / observations

- Load noise: the host was busy during review (load average 13.4 -> 12.1 on 16 CPUs). Even so, the bench's
  repeated-batch design kept CVs <= 3.0% and the p50s agree with the builder's two runs within a few percent, so
  the decoration-cache ratio (~2x) is credible; treat absolute times as +/- a few percent.
- Adding two metrics without bumping `SCHEMA_VERSION` means a previously saved v2 baseline is rejected by
  `validate_baseline` ("baseline has no metric ...") until re-saved. That is the harness's existing strict
  metric-set contract and a clear, fail-fast error, not a silent mis-compare.
- The mutation campaign itself was not run: `scripts/mutants.sh` mutates the source tree in place by default,
  which this review is not allowed to do. The config parses and enumerates mutants, and `mutants.toml` is unchanged.
- No wiki/OKF log entry is present in the working tree for this code change; that is outside the brief's OWN scope
  and presumably handled when the unit is committed.

## Verdict

**pass-with-findings** (two S4 informational findings, no blocking or behavioral regression).
