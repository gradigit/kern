# Regression review: KU-win-005 (block model v2 + inline spans)

- Reviewer: regression-reviewer subagent
- Baseline under protection: `5da14ad` (KU-win-004, accepted) for `kern-core` and
  `kern-bench`; earlier accepted behavior from KU-win-001/003 reconciliations.
- Inputs: `.swarm/units/KU-win-005/{brief,plan,build/report}.md`,
  `.swarm/units/KU-win-00{1,3,4}/reconciliation.md`, `windows/crates/kern-core`,
  `windows/crates/kern-bench`.
- Method (read-only on the repo; scratch only under `.swarm/scratch/KU-win-005/`):
  - `git status --porcelain`, `git diff --stat`, per-path diffs; removed-function check
    (`git show HEAD:<file>` vs working tree) for every modified source/test file.
  - `cargo build --release`, `cargo test` (full and per-suite), `cargo clippy --all-targets -D warnings`,
    `cargo fmt --check` in `windows/`.
  - Benchmark: `--runs 3 --warmup 1 --json` and a table run on the 3.8 MB fixture, plus a
    **controlled A/B** in scratch: HEAD `kern-core`+HEAD `kern-bench` vs working-tree
    `kern-core`+working-tree `kern-bench`, same machine, interleaved rounds.
  - **Behavioral A/B**: a scratch example compiled against HEAD and against the working tree dumps a
    digest of every block's id/kind/range/container path (plus `full_parse` cross-check and text
    length) for the whole fixture after 120 seeded edits and for 16 edge-case documents after 40
    edits each; the two outputs are diffed.
  - Shared 16-CPU machine; load average 19-28 during the review (other agent sessions).

**Verdict: pass-with-findings** - no regression of KU-win-001/003/004 behavior. The block model
refactor is behaviorally identical to HEAD (byte-identical digest) and made incremental reparse ~2x
faster. Findings are informational only (one API-construction caveat, one pre-existing load flake,
one cross-unit number change), all S4.

## Findings

| ID | Severity | Confidence | Finding | Evidence | Expected vs actual |
|---|---|---|---|---|---|
| F-RR-001 | S4 | High | `Block` gains a **private** `containers` field, so external crates can no longer construct it with a struct literal. All previous fields are still readable and the new `container_path()` accessor is additive, but construction outside `kern-core` is impossible. No in-repo consumer constructs `Block`. | `windows/crates/kern-core/src/block_index.rs:90-113` (HEAD had only public `id`, `kind`, `range`); repo-wide grep finds `Block {` only inside `block_index.rs` itself. | Expected: compatible or only additive public API. Actual: read/compare API is compatible plus new fields; struct-literal construction is no longer possible externally. Not exercised by any current consumer. |
| F-RR-002 | S4 | High | `cli_contract::json_combines_with_save_and_compare_baseline` is flaky under shared-machine load (the documented KU-win-004 flake). It failed in 2 of 3 full `cargo test` runs during this review (always that test, exit 1 from the baseline comparison) while 4 of 4 targeted runs passed. It is **not** caused by the new metric: failing pairs flagged pre-existing metrics too. | Full-run failures: `left: Some(1) right: Some(0)` at `tests/cli_contract.rs:156`. Manual save/compare pairs (stress fixture, debug binary): 3/5 passed; failing pairs flagged `edit_flat_vec_char_ms +44.1%`, `rope_build_ms +24.5%` (pair 1) and six metrics including `parse_ms +63.8%` (pair 4); load average 19-28. | Expected: 7/7 cli_contract. Actual: 6/7 intermittently under load, 7/7 when re-run. Pre-existing timing sensitivity of the harness, not a functional regression; `inline_parse_ms` adds one more short metric to the comparison, which can only add to the flake surface. |
| F-RR-003 | S4 | High | `incremental_reparse_ms` is now **~0.051 ms, ~2x faster** than the accepted ~0.105 ms, while the brief expected ~0.1. This is an improvement, not a regression, but KU-win-004's "257.6x" ratio claim is stale (now ~580x). Verified it is the block-index refactor, not the new metric's position in the workload order. | Controlled A/B on the same machine, `--runs 3 --warmup 1`: HEAD binary 0.1056 / 0.1075 ms; working-tree binary 0.0512 / 0.0510 ms. Moving the `inline_parse_ms` block after `incremental_reparse_ms` in a scratch copy still gives 0.0518 ms. Behavioral digest old == new over the whole fixture (120 edits) and 16 documents (40 edits each), so no work was skipped. | Expected (brief): ~0.1 ms. Actual: ~0.05 ms with identical block-index output. Re-derive cross-unit ratios; do not carry the KU-win-004 number forward. |

## Baseline comparison

Same fixture (`test-fixtures/native-editor-benchmark.md`, 3,789,017 bytes, sha256
`b353c617...364ca`), p50 in ms. "Prior accepted" = KU-win-004 build report; "Build report" =
KU-win-005 report; the last two columns are this review's interleaved A/B rounds (r1/r2) with the
HEAD binary and the working-tree binary. Brief targets: parse ~28, edit_rope ~0.6, Vec\<char\> ~262,
incremental ~0.1.

| Metric | Prior accepted | Build report | Old binary r1/r2 | New binary r1/r2 | Assessment |
|---|---|---|---|---|---|
| `parse_ms` | 26.846 | 28.832 | 29.189 / 31.099 | 30.134 / 29.607 | comparable (~+8%); matches the ~28 target within load spread |
| `edit_rope_ms` | 0.607 | 0.610 | 0.656 / 0.719 | 0.656 / 0.666 | comparable; matches ~0.6 |
| `edit_flat_vec_char_ms` | 270.680 | 230.344 | 276.679 / 251.624 | 286.886 / 259.941 | comparable to ~262; the report's 230 is the low end of the metric's own spread (CV up to 11.9%) |
| `incremental_reparse_ms` | 0.104 | 0.048 | 0.1056 / 0.1075 | 0.0512 / 0.0510 | **2x faster than accepted** (F-RR-003); no longer ~0.1 |
| `inline_parse_ms` | n/a (new) | 0.248 | n/a | 0.282 / 0.283 | new metric, ~14% above the report under this load; plausible |
| `rope_build_ms` | 1.004 | 1.058 | 1.139 / 1.118 | 1.036 / 1.134 | comparable (warm batch mean; not KU-win-001's process-cold ~3 ms) |
| `edit_flat_string_incl_utf8_index_ms` | 2163.833 | 2017.513 | 2401.790 / 2581.708 | 2183.802 / 2218.917 | high between-run spread; no regression |

The brief's four reference numbers are reproduced (parse, edit_rope, Vec\<char\>, incremental -
the last better than expected) and `inline_parse_ms` is new at ~0.28 ms for the first 200 blocks.
The standard JSON run during this review failed the variance gate (`parse_ms` CV 28.5%, plus five
other CVs > 10%) purely from external load; the table run with `--max-cv 100` passed, and the A/B
rounds above passed the gate except `old-r2` (load). This is the documented KU-win-003 behavior.

## Check results

1. **Public APIs and existing tests: PASS with F-RR-001.** `TextBuffer` gains only
   `char_to_byte` (tested on multibyte text, clamps out of range); `BlockIndex::block_containers`
   keeps its signature and semantics; `BlockIndex::parse_inlines` and the `inline` module are
   additive. `parser.rs` only widens `GFM_OPTIONS` to `pub(crate)` (same value). `lib.rs` adds the
   module and re-exports. No test function was removed from any modified file (checked per file
   against HEAD): 118 tests before, 140 now = 118 + 15 `inline` unit + 5 `block_index` + 1 `buffer`
   + 1 `inline_spans` integration. No fixture changed (sha256 above).
2. **Incremental invariant: PASS.** `incremental_blocks` 12/12 and `fixture_block_index` pass, and
   the scratch A/B digest (id, kind, range, container path, text length; `full_parse` cross-checked
   after every edit) is **byte-identical between HEAD and the working tree** over 120 seeded edits on
   the 3.8 MB fixture and 40 edits on each of 16 edge-case documents (empty, CRLF, tables, fences,
   setext, HTML, reference definitions, nested lists/quotes, tabs, task lists). The suffix-reuse and
   id-stability behavior therefore survived the move of the container stack from `Boundary` into
   `Block`.
3. **Harness: PASS.** Only `windows/crates/kern-bench/src/bench.rs` is modified
   (`main.rs` needed no change; `cli.rs`, `env.rs`, `gate.rs`, `metrics.rs`, `report.rs`,
   `Cargo.toml`, `Cargo.lock` diffs are empty). `SCHEMA_VERSION` is still 2
   (`report.rs:21`), the six previous metric names are unchanged and `inline_parse_ms` appears in
   both the table and the JSON (`metrics` and `batch_repetitions`). The sample is defined as the
   first `INLINE_BLOCKS = 200` blocks, matching the brief's example. The metric-name assertion in
   `bench.rs` was updated to the exact literal 7-name list (not made tautological).
4. **Numbers comparable: PASS with F-RR-003.** Table above: every pre-existing metric is within
   the observed load-induced spread of the accepted values; `inline_parse_ms` is new at
   ~0.28 ms. `incremental_reparse_ms` improved 2x - a deviation from the brief's ~0.1 expectation,
   but in the faster direction with behavior verified identical.
5. **Scope: PASS.** `git status --porcelain` shows only OWN paths:
   `windows/crates/kern-core/src/{block_index,buffer,lib,parser,inline}.rs`,
   `windows/crates/kern-core/tests/{incremental_blocks,fixture_block_index,inline_spans}.rs`,
   `windows/crates/kern-bench/src/bench.rs`, and the untracked `.swarm/units/KU-win-005/`
   (orchestrator-provided brief/plan/build plus this review). No `main.rs`, no `Cargo.lock`, no
   fixture, no `wiki/` or `.okf/` change.

## Quality claim spot-checks

- `cargo build --release`: exit 0.
- `cargo test -p kern-core`: 64 lib + 1 block_differential + 1 fixture_block_index (4.5-6.9 s) +
  1 fixture_line_perf + 12 incremental_blocks + 1 inline_spans + 3 randomized_buffer + 0 doc-tests,
  0 failures. `cargo test -p kern-bench --bin kern-bench`: 50 passed. `cli_contract`: 7 passed when
  run alone (see F-RR-002 for the load flake).
- `cargo clippy --all-targets -- -D warnings`: exit 0. `cargo fmt --check`: exit 0.
- `--json`: valid JSON, schema v2, fixture hash and document shape unchanged (423,212 parse events),
  `edit_equivalence: true`, seven metrics plus their `batch_repetitions`.

## Notes (not findings)

- The new `inline_parse_ms` runs before `incremental_reparse_ms` in the workload order; I checked
  this does not distort the incremental number (0.0518 ms with the order reversed).
- A baseline saved by the KU-win-004 harness is now rejected before the run (exit 2, "baseline has
  no metric `inline_parse_ms`"); deliberate and documented in the build report, and no baseline
  files are tracked.
- My first full `cargo test` run reached the kern-core suites and passed them; the two later full
  runs stopped at the `cli_contract` flake. Every suite passes when run on its own.
