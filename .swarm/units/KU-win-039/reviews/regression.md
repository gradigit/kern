# KU-win-039 regression review

Reviewer: regression review of KU-win-039 (interactive path optimization, kern-core/kern-layout).
Baseline: `HEAD = 7e6f56c` with the unit's working-tree changes applied (7 modified files under
`windows/crates/{kern-core,kern-layout}` plus the new `incremental.rs` test; untracked
`.swarm/units/KU-win-039/` and `.swarm/scratch/KU-win-039/`).
Scope reviewed: `windows/crates/kern-core`, `windows/crates/kern-layout`, `windows/crates/kern-view`
(kern-view unmodified), against the KU-win-013/015/016 reconciliations and the accepted baselines
(124 cmd/s mixed, 6.8 ms one-block sync, 133.3 MB engine memory).
Environment: Linux host, 16 cores, rustc/cargo 1.94.0, `x86_64-unknown-linux-gnu`; all builds and runs
below use an independent `CARGO_TARGET_DIR` under `.swarm/scratch/KU-win-039/review-target` (not the
builder's `windows/target`), so nothing is measured on the builder's artifacts.

Severity convention: S1 blocking, S2 major (silent wrong behavior), S3 moderate (edge case or
contained), S4 minor (test/tooling quality, documentation). Confidence: high / medium / low, based on
reproduction, not inspection alone.

## Findings

### F-RR-001 - The one-block sync A/B factor (19x) is not reproducible; the absolute target is

- Severity: S4 (no acceptance impact)
- Confidence: high (reproduced)
- Evidence: `layout-bench` on the HEAD snapshot binary
  (`.swarm/scratch/KU-win-039/baseline-target/release/layout-bench`, 2 runs) gives
  `sync-1-block-plain p50 3.881 / 3.615 ms` and `sync-1-block-marker 5.165 / 4.619 ms`, not the
  report's baseline `6.80 / 7.39 ms` (which comes from the KU-win-016 accepted baseline, measured
  under different machine load). The after binary (3 runs) gives `sync-1-block-plain 0.409 / 0.328 /
  0.422 ms` and marker `0.492 / 0.465 / 0.482 ms`. So the real A/B on this machine today is ~9-10x,
  not 19x; the report's own `speedup-1-block` gate against a full build is 680-885x (required 20x)
  and I reproduced 732x/885x/681x.
- Expected: the A/B speedup quoted in the report is reproducible from a same-machine baseline run.
- Actual: the speedup factor is load-dependent and ~2x overstated; every absolute number is
  reproducible or better. AC-3's target is absolute (`<= 2 ms`) and is met with a 5x margin.
- Suggested direction: quote the absolute sync time and gate ratio, and label the 6.8 ms baseline as
  the accepted (earlier, loaded) measurement rather than a same-session comparison.

### F-RR-002 - The gate section's "one pre-existing #[ignore]d replay test" does not exist in the run

- Severity: S4 (documentation only)
- Confidence: high
- Evidence: the full workspace run has exactly four ignored tests, all golden-regeneration tests:
  `spec_conformance.rs::regenerate_spec_golden`,
  `wrap_equivalence.rs::regenerate_wrap_defaults`,
  `paint_plan_golden.rs::regenerate_paint_plan_golden` and `::regenerate_shaped_paint_plan_golden`.
  No replay test is ignored (`replay::tests::a_shaped_run_total_is_not_ignored` passes; `grep
  '#\[ignore' windows/crates` finds only the four above).
- Expected: the report's gate summary describes the suite it ran.
- Actual: the sentence is stale; the rest of the gate summary (78 suites, 0 failures) matches.

### F-RR-003 - shell-bench fails the variance gate on two rows, not one

- Severity: S4 (pre-existing harness variance, untouched crate)
- Confidence: high (reproduced)
- Evidence: `shell-bench --json` (10 runs) reports `claim_safe: false`, variance gate failures on
  `decoration_sweep_ms` (CV 12.9%) **and** `find_query_ms` (CV 20.6%); the report names only
  `decoration_sweep_ms`. `command_mix_ms p50 265.6 ms` here vs the report's 366 ms (baseline 518).
  `kern-shell` is not modified by this unit, and the rows are headless-mock-metrics diagnostics.
- Expected: the report's shell-bench note lists every failing row of its run.
- Actual: one failing row is missing; the conclusion ("pre-existing environment variance") still
  holds - nothing in this unit can affect shell rows.

### F-RR-004 - Out-of-unit scratch is present in the worktree, though not produced by this unit

- Severity: S4 (hygiene)
- Confidence: high
- Evidence: `git status` shows untracked `windows/.swarm/` next to this unit's `windows/.swarm`-free
  paths. Its files are KU-win-011..038 logs (10 of them dated today, e.g.
  `KU-win-038/test-final.log`, `KU-win-034/shell-bench.json`); there is no KU-win-039 path under
  `windows/.swarm/`.
- Expected: AC-6 "no file outside OWN scope" is checkable as a clean statement.
- Actual: the tracked diff is strictly inside OWN (`kern-core`, `kern-layout`; zero deletions), so
  this is not this unit's output, but the worktree is not literally free of out-of-scope scratch.
  The orchestrator should clean it up (or AC-6 should be read as the tracked tree only).

## Before / after

All "after" ranges are my runs; "HEAD re-run" is the baseline snapshot binary on this machine today.
The accepted baselines are the KU-win-016/013 numbers the brief asks the A/B to use.

| Metric (3.8 MB fixture) | Accepted baseline | HEAD re-run today | Report after | Mine after | A/B vs accepted |
|---|---|---|---|---|---|
| command-bench mixed | 124 cmd/s | 117.5 / 124.1 / 139.9 (p50 124) | 1137 cmd/s | 1385 / 1487 / 1491 / 1528 / 1571 (p50 1491) | **12.0x** (>= 2x) |
| command-bench insert | 23.4 ms (report) | 18.7-18.9 ms | 0.88 ms | 0.76-0.82 ms | ~23x |
| command-bench backspace | 24.2 ms | 18.3-23.6 ms | 0.93 ms | 0.74-0.80 ms | ~25x |
| command-bench undo | 24.3 ms | 17.6-18.7 ms | 1.26 ms | 0.74-0.80 ms | ~25x |
| command-bench move-right | 3.0 ms | 2.25-2.56 ms | 0.99 ms | 0.73-1.16 ms | ~3x |
| layout sync 1-block (plain) | 6.8 ms | 3.62-3.88 ms | 0.35 ms | 0.33-0.42 ms | **<= 2 ms met** (F-RR-001) |
| layout sync 1-block (marker) | 7.39 ms | 4.62-5.17 ms | 0.52 ms | 0.47-0.49 ms | met |
| layout sync 16-block | 39.0 ms | 30.1-31.2 ms | 35.0 ms | 26.4-28.3 ms | ~1.15x, documented remainder |
| layout build (full) | 380-450 ms | 282-294 ms | ~383-422 ms | 287-300 ms | unchanged (noise) |
| `BlockIndex::apply_edit` middle | 16.6 ms | - | 0.34 ms | 0.30 ms | ~49x |
| LayoutEngine memory | 133.3 MB | 133.3 MB | 89.7 MB | **89.7 MB** | **-32.7%** |
| EditorState memory | 160.7 MB | 160.7 MB | 107.6 MB | **107.6 MB** | -33% |
| RSS | 167.4 MB | 167.2 MB | 112.2 MB | 112.7 MB | -54.5 MB |

`kern-bench`: exit 0, variance gate passed (`runs 5`, CV <= 10%), `edit_equivalence = true`,
`incremental_reparse_ms p50 0.157` (report 0.155).

## Verification detail

1. **No test removed or weakened.** `git diff` over the seven files: 0 removed `#[test]` attributes,
   0 removed assertions, 0 deleted files, no `#[ignore]`/`should_panic`/`cfg` changes; the only test
   change is the 30-line added `memory_stats_account_for_the_retained_slots` in
   `kern-layout/tests/incremental.rs`. The single added `#[allow(dead_code)]` is on
   `BlockIndex::is_safe_boundary`, kept per the no-deletion rule.
   Full workspace suite (debug, `--no-fail-fast`, independent build): **78 suites, 1192 passed,
   0 failed, 4 ignored** (all golden regeneration). No known flake appeared. Release re-run of the
   kern-core/kern-layout/kern-view suites: **42 suites, 598 passed, 0 failed, 2 ignored**.
2. **Differential oracles re-run.** All pass in both profiles: incremental reparse == full parse
   (`kern-core/tests/incremental_blocks.rs`: `randomized_edits_match_full_parse` over 2 seeds x 600
   edits, `adversarial_repros_match_fresh_parse`, `randomized_edits_from_empty_document`, plus
   `kern-bench` `incremental_reparse_edit_matches_a_full_parse`); cached == uncached
   (`cached_decoration_matches_uncached_on_fixture_and_generated_documents`,
   `cache::stays_bounded_and_agrees_with_uncached_parses_under_random_edits`); engine == fresh layout
   (`differential_against_fresh_layout_after_every_edit` 40 seeds x 40 edits, block structure vs
   pulldown-cmark, `engine_constructed_from_an_edited_index_matches_a_fresh_layout`); view == fresh
   layout (`assert_layout_is_fresh` across commands/randomized/composition/metrics,
   `seeded_random_command_replay_keeps_invariants`, `seeded_replay_with_multiline_definitions_matches_a_fresh_layout`).
3. **Benches re-run.** `command-bench` 5 runs, `layout-bench` 3 runs (after) and 2 runs (baseline
   binary), `kern-bench` 1 run, `shell-bench` 1 run. Numbers in the table above; all report numbers
   reproduce within load noise or came out better. The one exception is the baseline one-block sync
   (F-RR-001).
4. **Cargo manifests unchanged.** `git diff`/`git status` show no change to any `Cargo.toml` or
   `Cargo.lock`.
5. **Scope.** Tracked changes are only `windows/crates/kern-core/**` and
   `windows/crates/kern-layout/**` (both OWN); `kern-view` is untouched. Zero deleted files.
   `cargo build --release`, host clippy (`-D warnings`), GNU-target clippy
   (`--target x86_64-pc-windows-gnu --all-targets -- -D warnings`) and `cargo fmt --check` all exit 0
   in the independent build.

## Observations (not findings)

- `LayoutEngine::sync`'s identity fast path still walks from the caret block to the end of the
  document when no block content changed (`after_start == 0` is `.max(window_start)`-ed to the
  document end), so a caret move clones every slot's source string (`move-right 0.73 ms`, still 3x
  better than HEAD's 2.4 ms). The O2 description "only the changed window" is optimistic, but this
  is not a regression.
- Stale `BlockSlot::containers`/`leaf` for blocks outside the sync window cannot affect geometry
  (containers are only a reuse key), and a later edit in that region rebuilds conservatively.

## Verdict

**pass-with-findings** - no regression: all suites pass in debug and release, the differential
oracles (incremental == full, cached == uncached, engine == fresh, view == fresh) pass, manifests and
scope are clean, and the three AC-3 targets are met or exceeded (12x mixed throughput, 0.33-0.42 ms
one-block sync, -43.6 MB engine memory). The findings are S4: one A/B factor is overstated
(F-RR-001), and three report/environment statements are slightly inaccurate (F-RR-002/003/004).
