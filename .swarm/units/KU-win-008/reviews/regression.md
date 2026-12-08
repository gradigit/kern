# Regression review: KU-win-008 (decoration model v1)

- Reviewer: regression-reviewer subagent
- Baseline under protection: `5fcff94` (KU-win-007, accepted) for `kern-core`
  and `kern-bench`; earlier accepted behavior from KU-win-003/004/005/006.
- Inputs: `.swarm/units/KU-win-008/{brief,plan,build/report}.md`,
  `.swarm/units/KU-win-00{5,6,7}/reconciliation.md`, `windows/crates/kern-core`.
- Method (read-only on the repo; scratch only under
  `.swarm/scratch/KU-win-008/`): `git status`/`git diff` scope audit; public-item
  and `#[test]` inventory against HEAD; full `cargo test`; `cargo build
  --release`; `cargo clippy --all-targets -- -D warnings`; `cargo fmt --check`;
  and an A/B harness - one identical integration test compiled first against a
  pristine `git archive HEAD` tree and then against a copy overlaid with the
  working-tree `kern-core` files, dumping every span of the span-only API for
  byte-for-byte diffing; plus a timing probe on both sides.
- Environment: shared 16-CPU machine, load average 10.5 during the review;
  absolute timings are load-affected, the A/B ratios are same-machine,
  same-compiler and back-to-back.

**Verdict: pass-with-findings** - no regression of any previously accepted
behavior, no test removed or weakened, and the span-only API produces
byte-identical output to HEAD. The single finding is an S4 performance
observation on the compatibility path, not a correctness or scope problem.

## Findings

| ID | Severity | Confidence | Finding | Evidence | Expected vs actual |
|---|---|---|---|---|---|
| F-RR-001 | S4 | High | The span-only entry points are slower than at HEAD because each call now builds the full `InlineParse` (arena sort, per-link `subtree_text`) and derives spans from it. This is an inherent cost of the unit's design, not a bug, but it lands on the hot path still used by `InlineCache` and `kern-bench` (`inline_parse_ms`). | Timing probe (release, 100 passes over all 27,096 fixture blocks, 3 runs each): HEAD `38.15 / 38.50 / 38.91 ms`, now `51.14 / 52.77 / 53.01 ms` per pass (~1.37x, median 38.5 -> 52.8 ms). Debug: ~316 -> ~380 ms (~1.20x). Span totals equal (8,491,676) on both sides, so the workload is identical. | Expected: some overhead from building the richer model. Actual: ~37% in release on `parse_inlines*`. No gate fails and kern-bench is unchanged this unit, so `inline_parse_ms` will simply report the higher number. Follow-up suggestion (not this unit): let the cache store `InlineParse` (the report already lists this) or add a spans-only fast path, and re-baseline `inline_parse_ms` once kern-bench call sites can change. |

## Span-only A/B against HEAD

The harness exercises only APIs that exist at HEAD (`parse_inlines`,
`parse_inlines_with`, `parse_inlines_in_block`, `parse_inlines_in_block_with`,
and the `BlockIndex` methods), so the same source compiles against both trees.
Each span is dumped as `tag kind start..end`; the two dumps are compared with
`diff` and `sha256sum`.

| Corpus | Cases | Span records | HEAD vs now |
|---|---|---|---|
| Benchmark fixture, every block, 4 entry points | 27,096 blocks | 336,304 | identical |
| Seeded random strings over Markdown/Unicode alphabet, 4 `start_byte` offsets | 3,000 x 4 | 22,076 | identical |
| Structured documents with reference definitions and mixed blocks | 400 docs | 11,248 | identical |
| Hand-picked edge cases (empty, lone delimiters, escapes, CRLF, multibyte, links, images) | 21 | 21 | identical |
| **Total** | | **369,649** | **byte-identical** (both dumps 16,461,023 bytes, sha256 `295afb631ee5...`) |

This covers both views that matter for compatibility: spans with and without a
`DefinitionMap` (reference resolution), and block-local vs `BlockIndex` entry
points (range shifting by `start_byte`, including multibyte sources).

## Test-suite comparison

Every suite at HEAD is still present. Per-file `#[test]` counts: `inline.rs`
17 -> 28, new `decoration.rs` 18 unit + 6 integration; no other file changed.
No test was removed, renamed, `#[ignore]`d or weakened - a diff of the whole
`#[cfg(test)]` module of `inline.rs` against HEAD has **zero removed lines**
(only additions, plus one extra assertion in `out_of_range_block_is_empty`).

| Suite | HEAD (5fcff94) | Now | Delta |
|---|---|---|---|
| kern-bench unit | 54 | 54 | 0 |
| cli_contract | 7 | 7 | 0 |
| kern-core lib | 85 | 114 | +29 (11 inline tree + 18 decoration) |
| block_differential | 1 | 1 | 0 |
| decoration (new) | - | 6 | +6 |
| fixture_block_index | 1 | 1 | 0 |
| fixture_line_perf | 1 | 1 | 0 |
| incremental_blocks | 12 | 12 | 0 |
| inline_spans | 3 | 3 | 0 |
| randomized_buffer | 3 | 3 | 0 |
| reference_links | 15 | 15 | 0 |
| **Total** | **182** | **217** | **+35, all additive** |

The HEAD lib count (85) was measured by running the HEAD copy's
`cargo test -p kern-core --lib`, not inferred.

## Check results

1. **Existing APIs and tests: PASS.** No public item was removed: comparing
   `pub` declarations of `inline.rs` at HEAD and now, the only differences are
   additions (`InlineNode`, `InlineParse`, `LinkInfo`, `LinkTarget`,
   `parse_inline_tree*`). `InlineSpan { kind, range }` is unchanged, and
   `lib.rs` still re-exports the four old `parse_inlines*` functions plus
   `InlineKind`/`InlineSpan`. All 17 HEAD inline tests are present and pass;
   the full run is 217 tests, 0 failures. No manifest or lockfile change.
2. **Span-only wrappers: PASS.** See the A/B table - 369,649 records,
   byte-identical output to the pre-unit implementation.
3. **Reference resolution, cache, block incremental: PASS.** `reference_links`
   15/15 (incl. the seeded whole-document differential and
   `default_entry_point_is_not_quadratic_in_blocks`); `cache` 6/6 (incl.
   definition invalidation and the multibyte stale-span regression);
   `incremental_blocks` 12/12 (incl. `randomized_edits_match_full_parse`),
   `block_differential` 1/1, `fixture_block_index` 1/1.
4. **kern-bench / schema: PASS.** `git diff --stat -- windows/crates/kern-bench`
   is empty and nothing under it is modified; its 54 unit + 7 CLI tests pass
   against the new `kern-core`. No schema change: `InlineSpan` and all existing
   public types keep their shape, additions are new types only.
5. **Scope: PASS.** Tracked changes are `.swarm/program.md` (the orchestrator's
   pre-existing status-table edit, confirmed to only add the KU-win-007 commit
   hash and the KU-win-008 row), `kern-core/src/inline.rs`,
   `kern-core/src/lib.rs`; untracked are `kern-core/src/decoration.rs`,
   `kern-core/tests/decoration.rs` and the unit's `brief.md`/`plan.md`
   (`build/report.md` is gitignored under `build/`). Nothing else - no
   `kern-bench`, no manifests, no fixture change.

## Notes (not findings)

- `cargo build --release`, `cargo clippy --all-targets -- -D warnings` and
  `cargo fmt --check` all exit 0 when rerun independently.
- Timing caveat: the machine was not quiet (load ~10.5); the A/B ratio comes
  from alternating runs on the same machine in one sitting, so it is reliable
  even though absolute numbers are inflated.
- The new tree/decoration API is new surface, so it has no HEAD counterpart to
  A/B against; its evidence is the unit's own 6 integration + 18 unit tests
  (tiling, text property, caret reveal, seeded fuzz), all passing.
- Scratch artifacts: `.swarm/scratch/KU-win-008/{inline.diff, inline.HEAD.rs,
  ab/, ab_dump.rs, ab_time.rs, cargo-test.log, ab/*.dump.txt}`.
