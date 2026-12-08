# KU-win-015 regression review

Reviewer: regression subagent
Baseline: HEAD `e8f0730` (Add headless editor view model, KU-win-014)
Scope reviewed: `windows/crates/kern-layout/**` working-tree changes, plus scope of `.swarm/program.md`.

## Verdict

**pass** (no findings)

## Findings

None. No `F-RR-nnn` items: every regression check below produced identical or additive-only results.

## Comparison table

| # | Check | Baseline (HEAD e8f0730) | Current tree | Result |
|---|---|---|---|---|
| 1 | Existing layout API | M0 API | No public signature changed; `lib.rs` only adds exports (`engine::*`, `CountingMetrics`, `WorkCounts`); `wrap_display_line`/`WrappedLine` are `pub(crate)` | additive only |
| 1 | Existing tests | 60 kern-layout tests across 6 targets | No existing test file modified, no `#[ignore]` added/removed; only `tests/incremental.rs` is new (7 `#[test]`) | unchanged, not weakened |
| 2 | `Layout::build` output over the 3.8 MB fixture | HEAD tree | Byte-identical A/B, 27 configurations, 731,728 dump lines, sha256 `c135a2f700e5876cd083f8737963fca0f3fbf4028f3a9b345ddee93cb89645bd` for both | identical |
| 3 | Workspace test suites | all green at e8f0730 | `cargo test --workspace`: all green (kern-bench 55 + 7, kern-core 152 + integration files, kern-layout 67, kern-view suites) | pass |
| 3 | kern-layout counts | 11 + 14 + 26 + 1 + 8 = 60 | 11 unit + 14 hit_testing + 7 incremental + 26 layout_contract + 1 randomized + 8 viewport_contract = 67 | unchanged + 7 new |
| 4 | Other crates | - | Only `kern-layout` files in `git status`; `windows/Cargo.toml` and `windows/Cargo.lock` have no diff | pass |
| 5 | File scope | - | OWN paths (`windows/crates/kern-layout/**`, `.swarm/units/KU-win-015/build/**`) plus `.swarm/program.md` (orchestrator bookkeeping); no other path modified | pass |

Supporting gates re-run independently: `cargo fmt --all --check` clean, `cargo clippy --workspace --all-targets -- -D warnings` exit 0.

## Evidence for check 2 (A/B of the `wrap_display_line` extraction)

Method: exported HEAD (`git archive HEAD`) and a copy overlaid with the working-tree `kern-layout` files into `.swarm/scratch/KU-win-015/regression/{head,work}`; the same dump binary (`layout-ab.rs`) built against both; outputs diffed.

Per layout the dump hashes every `LineBox` field (block, line, source/display/content ranges, x, y, width, height, baseline; floats as bit patterns) grouped per block, every `BlockLayout` field (source/display ranges, line range, height bits), the display range, total height bits, `HeightSummary::y_for_line` for every line prefix, `height_of`, `line_at_y` over a sweep (negative, 0, fractional, every ~977 px, exact boundaries, total, NaN, MAX), `display_at_source`/`line_at_source`/`block_at_source`/`block_at_y`/`line_at_display` (both affinities) probes and viewport probes (including NaN scroll, zero/negative height).

Configurations: widths {960, 400, 200, 123.5} x metrics {monospace, proportional} x reveal {none, caret at len/3, caret at len/2}, plus line heights 18.4, 13.7 and 0.0. Width 960 / monospace / none is exactly `Layout::build`.

Negative control: mutating one line of the wrapping core in the scratch copy (`last_range = ranges.len() - 1` -> `usize::MAX`) changed the dump (diff of 1,463,346 lines), so the harness detects a subtle wrapping change rather than comparing vacuous output. The scratch copy was restored afterwards.

## Notes (non-findings)

- `layout-bench.rs` changes are additive: all pre-existing measurements (index-build, layout-build, caret-rect, point-offset) are kept and the one-block sync gate is new (>= 20x, exits non-zero below it); no existing measurement or threshold was weakened.
- Documented limitations in `build/report.md` (marker-block definition rebuild, O(n) sync remainder, no viewport-limited layout) are new-API limitations, not regressions of existing behavior.
