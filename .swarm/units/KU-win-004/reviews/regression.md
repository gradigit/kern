# Regression review: KU-win-004 (block index + incremental Markdown reparser)

- Reviewer: regression-reviewer subagent
- Baseline under protection: `32450f7` (KU-win-003, accepted) for the harness and
  `9703a1b`/KU-win-001 for `kern-core`; last accepted same-machine numbers from
  `.swarm/units/KU-win-003/reviews/regression.md`.
- Inputs: `.swarm/units/KU-win-004/{brief,plan,build/report}.md`, `.swarm/units/KU-win-001/reconciliation.md`,
  `.swarm/units/KU-win-003/reconciliation.md`, `windows/crates/kern-core`, `windows/crates/kern-bench`.
- Method (read-only; scratch under `/tmp/opencode/ku-win-004-rr/`):
  - `git status --porcelain`, `git diff --stat 32450f7` and per-path diffs for scope, API changes and
    harness internals.
  - `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` in `windows/`.
  - Three benchmark runs on the same fixture: one table run and one JSON run of
    `--runs 3 --warmup 1`, plus a small scratch probe (release, path dependency on `kern-core`) that
    replays the exact edit-selection logic and times edits at the document midpoint.
  - Shared 16-CPU machine, load average ~7.4 during the review (other agent sessions).

**Verdict: pass-with-findings** - no regression of the KU-win-001/KU-win-003 behavior; all
existing metrics are comparable and `kern-core`'s public surface only grew. The findings are about
the new metric's representativeness and one relaxed test assertion, not about broken prior
behavior.

## Findings

| ID | Severity | Confidence | Finding | Evidence | Expected vs actual |
|---|---|---|---|---|---|
| F-RR-001 | S3 | High | `incremental_reparse_ms` is **not measured on a mid-document paragraph edit**: when the document midpoint is not inside a paragraph block (it is inside an ordered list in the fixture), `mid_document_paragraph_edit` falls back to the *first* paragraph, so the measured edit is at char 112, ~1.89M chars from the midpoint. The build report and the function doc say "mid-document"/"nearest". | `windows/crates/kern-bench/src/bench.rs:248-273` (fallback is `.find(|b| b.kind == Paragraph)`, not nearest); probe: midpoint 1,890,596 is in `OrderedList` 1,890,516..1,890,604, chosen paragraph is 43..181; warm 200-rep timings: chosen edit 0.275-0.279 ms, edit at true midpoint 1.34-1.37 ms, nearest paragraph 0.098-0.100 ms. The chosen-edit timing matches the harness p50 (0.270-0.272 ms), confirming the identification. | Expected (brief AC-3): one mid-document paragraph edit. Actual: first paragraph near the document start; the true midpoint edit is ~5x slower, so the recorded ~100x ratio would be ~20x at the midpoint. The metric still proves "incremental << full parse" (20x at worst case), but the "mid-document" claim is not supported. |
| F-RR-002 | S4 | High | An existing harness assertion was relaxed instead of updated: `assert_eq!(names.len(), 5)` became `assert_eq!(names.len(), Metric::ALL.len())`, which is tautological because `names` is derived from `Metric::ALL`. | `windows/crates/kern-bench/src/bench.rs:391-399`; diff hunk replaces the literal 5. The uniqueness/dedup assertion is unchanged and still meaningful. | Expected: keep an independent count check (`6`) or assert the exact expected name set. Actual: the length check can no longer catch a metric accidentally dropped from `Metric::ALL`. No behavior change; test coverage intent slightly weakened. |

## Baseline comparison

Same fixture (`test-fixtures/native-editor-benchmark.md`, 3,789,017 bytes, sha256
`b353c617...364ca`), same machine, p50 in ms. "Last accepted" = KU-win-003 regression review
medians of 4 invocations with the v2 harness. This run = two invocations (JSON; table run in
parentheses).

| Metric | KU-win-001 baseline | Last accepted (KU-win-003) | This run | This / last | Assessment |
|---|---|---|---|---|---|
| `parse_ms` | 30.0 | 28.65 | 27.232 (27.242) | 0.95x | within noise |
| `edit_rope_ms` | 0.598 | 0.641 | 0.622 (0.640) | 0.97x | within noise |
| `edit_flat_string_incl_utf8_index_ms` | 2311.6 | 2254.3 | 2078.0 (2063.8) | 0.92x | faster; high between-run spread, no regression |
| `edit_flat_vec_char_ms` | 261.8 | 265.0 | 263.2 (267.9) | 0.99x | within noise |
| `rope_build_ms` | 3.0 (process-cold, not comparable) | 1.05 (warm) | 1.008 (1.034) | 0.96x | comparable to the warm baseline only |
| `incremental_reparse_ms` | n/a | n/a | 0.270 (0.272) | new | reproduces the build report's 0.271; parse/incremental = 100.8x (100.2x) |

Incremental edit location (scratch probe, release, 200 warm repetitions each):

| Edit target | Char offset | p50 |
|---|---|---|
| Harness-selected paragraph (actually the first paragraph) | 112 | 0.275-0.279 ms |
| True document midpoint (inside an ordered list) | 1,890,560 | 1.34-1.37 ms |
| Nearest paragraph to the midpoint | 2,334,605 | 0.098-0.100 ms |

## Check results

1. **`kern-core` public API and existing tests: PASS.** `buffer.rs`, `parser.rs` and `rng.rs` are
   byte-identical to `32450f7`; `lib.rs` only adds `pub mod block_index` and root re-exports
   (`Block`, `BlockIndex`, `BlockKind`, `Container`, `ContainerKind`) - additive. The 25 pre-existing
   unit tests are all still present (43 total = 25 + 18 new `block_index` tests); `randomized_buffer`
   (3) and `fixture_line_perf` (1) are unchanged and pass. No fixture changed.
2. **Harness internals: PASS, with F-RR-002.** Only `windows/crates/kern-bench/src/bench.rs` is
   modified (`main.rs` needed no change; `git diff` for `cli.rs`, `env.rs`, `gate.rs`, `metrics.rs`,
   `report.rs`, `main.rs`, `Cargo.toml`, `Cargo.lock` is empty). Runtime JSON reports
   `schema_version: 2` (`report.rs:21`), the six metric names are the five old ones plus
   `incremental_reparse_ms`, and the new metric appears in both the table and the JSON
   (`metrics` and `batch_repetitions`). `kern-bench` unit tests 50 (was 49; one new test),
   `cli_contract` 7.
3. **Numbers comparable: PASS.** Table above; every pre-existing metric is at or below the last
   accepted value within the documented noise. `incremental_reparse_ms` reproduces 0.270-0.272 ms.
   The representativeness caveat is F-RR-001.
4. **Fixture-scale test: PASS.** `fixture_block_index::fixture_index_matches_full_parse_across_edits`
   takes 5.46-5.58 s in the debug suite, asserts the index has >1000 blocks (actual 27,096),
   asserts index == full parse on the fresh 3.8 MB fixture and after 4 seeded edits (including
   `\n```\n`, `\n\n`, `- ` and a table header), and checks the buffer text and non-overlapping,
   in-range blocks after each edit. It compares kinds/ranges only; container stacks are covered by
   the 600-edit randomized tests. Time and assertions are reasonable.
5. **Scope: PASS with a note.** All `windows/` changes are in OWN paths
   (`kern-core/src/{lib.rs,block_index.rs}`, `kern-core/tests/{incremental_blocks,fixture_block_index}.rs`,
   `kern-bench/src/bench.rs`). `git status` also shows the pre-existing orchestrator edit
   `.swarm/program.md` and the provided `.swarm/units/KU-win-004/` brief/plan/build files, both
   disclosed in the build report and outside the builder's changes.

## Quality claims spot-checked

- `cargo build --release`: exit 0 (the release bench binary was rebuilt and run).
- `cargo test`: kern-bench 50, cli_contract 7, kern-core 43, fixture_block_index 1, fixture_line_perf 1,
  incremental_blocks 11, randomized_buffer 3, doc-tests 0 - 0 failures.
- `cargo clippy --all-targets -- -D warnings`: exit 0. `cargo fmt --check`: exit 0.
- `--json`: valid JSON, schema v2, fixture hash and document shape unchanged (423,212 parse events),
  `incremental_reparse_ms` present, `edit_equivalence: true`.
- Variance gate: PASS in the JSON run (all CVs <= 4.3%); FAIL in the table run under shared load
  (`parse_ms` CV 14.4%). This is the documented KU-win-003 behavior, not a regression.

## Notes (not findings)

- A baseline saved by the KU-win-003 harness (5 metrics) is now rejected before the run with exit 2:
  `baseline has no metric \`incremental_reparse_ms\`` (`gate.rs:115-126`). This is deliberate (no
  silent comparison) and no baseline files are tracked in the repo, but any local baseline must be
  re-saved.
- `rope_build_ms` is still the warm batch mean (~1.0 ms), not KU-win-001's process-cold ~3 ms; do
  not mix the two in one table.
- `wiki/windows-benchmark-harness.md:28` still calls KU-win-004 the "bench statistics unit"; the
  wiki is outside this unit's scope (brief DENY), so the orchestrator/OKF pass should update it.
