# KU-win-040 regression review

Reviewer: regression review of KU-win-040 (bound the layout audit to the actual reparse range).
Baseline: `HEAD = 08a524e` (KU-win-039 final, on top of `d5e55da`) with the unit's working-tree changes
applied: 4 modified files under `windows/crates/{kern-core,kern-layout}` (2 sources, 2 test files),
untracked `.swarm/units/KU-win-040/` and the pre-existing `windows/.swarm/` scratch.
Scope reviewed: `windows/crates/kern-core`, `windows/crates/kern-layout` (OWN), and
`windows/crates/kern-view` (unmodified, exercised through `command-bench`). `.swarm/program.md`
(one added row) is the orchestrator's file.
Environment: Linux host, 16 cores, rustc/cargo 1.94.0, `x86_64-unknown-linux-gnu`; shared machine
with load from unrelated projects. All builds and runs below are independent: HEAD was extracted
with `git archive` into `.swarm/scratch/KU-win-040/ku39-final`, and every scratch binary was built
into `.swarm/scratch/KU-win-040/review-target` (never the builder's `windows/target`, except the
already-built bench binaries there, which are dated after the final source edit).

Severity convention: S1 blocking, S2 major (silent wrong behavior), S3 moderate (edge case or
contained), S4 minor (measurement, test/tooling quality, documentation). Confidence: high / medium /
low, based on reproduction, not inspection alone.

## Findings

### F-RR-001 - The KU-win-039 one-block reference (3.68 ms) is load-dependent; the median is ~4.5 ms

- Severity: S4 (no acceptance impact)
- Confidence: high (reproduced)
- Evidence: `layout-bench` on the KU-win-039 final tree, rebuilt from `HEAD` in my own target dir,
  3 interleaved rounds: `sync-1-block-plain` p50 **3.602 / 4.483 / 5.255 ms** (median 4.483),
  `sync-1-block-marker` 4.151 / 4.713 / 4.944 (median 4.713) - see `rr-layout-ku39-{1,2,3}.log`.
  The build report's table quotes 3.68 ms as the KU-win-039 final value; that is the optimistic
  edge of what HEAD reproduces today, the median is ~22% higher.
- Expected: the quoted reference is a same-machine measurement that reproduces.
- Actual: the absolute value is load-dependent. No acceptance impact: KU-win-040 measures
  **0.088 / 0.090 / 0.156 ms** on the same rounds (median 0.090), i.e. >=23x faster than the *best*
  KU-win-039 sample and ~50x on medians; the 37.9 MB fixture is 124.456 -> 3.481 ms (35.8x).
- Suggested direction: quote the KU-win-039 reference as a range, like the pre-039 baseline column.

### F-RR-002 - `kern-bench` `cli_contract` timing flake reappeared under load (pre-existing, documented)

- Severity: S4 (pre-existing harness flake, untouched crate)
- Confidence: high (reproduced twice)
- Evidence: `json_combines_with_save_and_compare_baseline` failed in my first full workspace run
  and once standalone (`cargo test -p kern-bench --test cli_contract`), with the bench's variance
  gate exiting 1 under load (`display_map_ms` CV 13.2%, `incremental_reparse_ms` CV 22.0%,
  `inline_tree_parse_ms` CV 17.2%); it passed in the final full run. `.swarm/program.md` documents
  it as a known pre-existing flake (excluded from Windows CI), and `kern-bench` is not modified by
  this unit.
- Expected: the workspace suite is green (`--no-fail-fast`), with known flakes noted.
- Actual: the final full run is green (79 targets, 1204 passed, 0 failed, 4 ignored, exit 0); this
  is the documented flake, not a regression.

## Before / after

3.8 MB fixture, p50 per run, medians (range) of 3 interleaved rounds per binary; KU-win-039 final
is my own `HEAD` build, KU-win-040 is the working tree. Raw logs: `rr-*.log` in
`.swarm/scratch/KU-win-040/`.

| Metric | KU-win-039 final | KU-win-040 | Change |
|---|---|---|---|
| layout sync-1-block-plain | 4.483 ms (3.602-5.255) | **0.090 ms** (0.088-0.156) | ~50x (>=23x worst case) |
| layout sync-1-block-marker | 4.713 ms (4.151-4.944) | **0.231 ms** (0.213-0.564) | ~20x |
| layout sync-16-block (general path) | 30.803 ms (28.671-50.103) | 39.820 ms (38.114-39.916) | see observation 1 |
| layout-build (full) | 287.475 ms (281.505-335.773) | 309.809 ms (286.469-325.927) | unchanged (noise) |
| command insert | 5.308 ms (5.069-5.394) | **0.614 ms** (0.610-0.692) | ~8.6x |
| command backspace | 5.257 ms (4.853-6.476) | **0.573 ms** (0.567-0.816) | ~9x |
| command undo | 4.933 ms (4.690-5.482) | **0.594 ms** (0.567-0.980) | ~8x |
| command move-right | 0.276 ms (0.247-0.302) | 0.320 ms (0.313-0.374) | unchanged |
| command move-down | 0.344 ms (0.327-0.360) | 0.358 ms (0.330-0.373) | unchanged |
| command mixed | 566 cmd/s (560-583) | **2687 cmd/s** (1965-2708) | 4.7x (>=3.4x worst case) |
| 10x fixture (37.9 MB) sync-1-block-plain | 124.456 ms | **3.481 ms** | 35.8x |
| LayoutEngine memory | 89.7 MB | 89.7 MB | unchanged |
| EditorState memory | 107.6 MB | 107.6 MB | unchanged |
| `engine.memory_stats().total()` | 85.9 MB | 85.9 MB | unchanged |
| RSS | 113.0 MB | 113.1 MB | unchanged |

The two figures named in the task reproduce: the mixed throughput is 583 cmd/s in round 1 of the
KU-win-039 build (report: 582), and the one-block sync is 3.602 ms in the best HEAD round (report:
3.68). The direction and size of the KU-win-040 improvement are robust across every round.

## Verification detail

1. **No test removed or weakened.** Whole working diff: 5 removed lines, all refactors/moves
   (`assert_matches_fresh` call replaced by a block that keeps it plus the new contract check;
   `blocks_unchanged`, `old_len`, `revision_delta` moved). Only `#[test]` attributes were added
   (7 new tests: 5 in `kern-core/src/block_index.rs`, 2 in `kern-layout/tests/incremental.rs`), no
   `#[ignore]`/`should_panic`/`cfg` changes, no deleted files. Full workspace
   `cargo test --workspace --no-fail-fast`: **79 test targets, 1204 passed, 0 failed, 4 ignored**
   (the four golden-regeneration tests), exit 0.
2. **Differential oracles re-run.** In-tree (all pass in that suite): incremental reparse == full
   parse (`randomized_edits_match_full_parse` + the new reparse-range contract oracle in
   `kern-core/tests/incremental_blocks.rs`), engine == fresh layout
   (`differential_against_fresh_layout_after_every_edit`, 40 seeds x 40 edits), view == fresh
   layout (`seeded_replay_with_multiline_definitions_matches_a_fresh_layout`, randomized view
   tests). Independent `ku39-verify` probe, copied to scratch and rebuilt against the working
   tree: `repros` (F-AR-001/002/003) PASS, `errors` PASS, F-VF-001 20-byte case PASS, seed 616
   (plain) PASS, seed 54 (view path) PASS, seed 2452 PASS, plain fuzz seeds 0-999 (50,000 syncs)
   PASS, view-path fuzz seeds 0-499 (25,000 syncs) PASS. Seed 1709 fails with the documented
   definition-map divergence, and it fails **identically** on the KU-win-039 final build (same 20
   mismatch lines, same truncation) - pre-existing, not a regression.
3. **Benches re-run** as in the table (3 interleaved rounds each, 10x fixture once each).
4. **Memory unchanged at the improved level.** Same counting-allocator profiler on both trees:
   KU-win-039 final 89.7 / 107.6 / 85.9 MB (RSS 113.0), KU-win-040 89.7 / 107.6 / 85.9 MB
   (RSS 113.1) - identical live-heap figures, the 0.1 MB RSS difference is process noise. The
   engine breakdown also matches the KU-win-039 report (slots 12.5, map-entries 43.6, ...).
5. **No Cargo change; scope.** `git status`/`git diff` show no `Cargo.toml`/`Cargo.lock` change.
   Tracked changes are only `windows/crates/kern-core/**` and `windows/crates/kern-layout/**`
   (both OWN) plus `.swarm/program.md` (orchestrator); untracked is this unit's own
   `.swarm/units/KU-win-040/` (deliverables) and the pre-existing `windows/.swarm/` scratch.
   Zero deletions or renames.

## Observations (not findings)

1. `sync-16-block` (the multi-edit general path) measured 38.1-39.9 ms here vs 28.7-50.1 ms on
   KU-win-039 final (medians 39.8 vs 30.8). The general path is byte-identical in this diff -
   `bounded_sync` returns `None` immediately for a multi-edit batch - and the machine is shared,
   so I do not attribute this to the unit; the unit's own report already labels its 42.3 ms as
   noise. It deserves a re-measurement on a quiet machine.
2. The report's RSS (112.1 MB) differs from mine by 1 MB while every live-heap figure matches
   exactly - process-level noise, not a memory change.
3. The report's "quiet run" one-block value (0.089 ms) matches my quiet rounds (0.088/0.090 ms),
   so its low end is reproducible too.

## Verdict

**pass-with-findings** - no regression. The full suite is green with no test weakened, the
differential oracles (incremental == full, engine == fresh, view == fresh) and the verifier's
repros, seeds and fuzz sweeps pass (seed 1709 is identical on HEAD), the one-block sync goes from
~3.6-5.3 ms to ~0.09-0.16 ms (>=23x), mixed throughput from ~566-583 to ~1965-2708 cmd/s (3.4-4.7x),
the 37.9 MB fixture from 124.5 ms to 3.5 ms, memory is exactly unchanged at 89.7 MB engine /
107.6 MB EditorState, and the scope and manifests are clean. The findings are S4: one
load-dependent reference figure (F-RR-001) and the documented pre-existing bench flake (F-RR-002).
