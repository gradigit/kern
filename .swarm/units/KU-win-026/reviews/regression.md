# KU-win-026 regression review

Reviewer: regression subagent. Baseline: HEAD `16bf3b7` (KU-win-025 accepted).
Reviewed tree: the KU-win-026 working tree (uncommitted) in `~/Projects/kern`.

## Verification runs

All commands in `windows/` on this Linux host (rustc 1.94.0). Full logs in
`.swarm/scratch/KU-win-026/`.

| Command | Result |
|---|---|
| `cargo test --workspace --no-fail-fast` | exit 0: 57 suites, **782 passed, 0 failed** |
| `cargo build --release` | exit 0 |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | exit 0 (only the pre-existing `windres` resource-compiler warning) |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| `cargo fmt --all -- --check` | exit 0 |

Known flakes: both timing-sensitive suites (`kern-core` `fixture_line_perf`, `kern-bench`
`cli_contract`) passed in this run. The earlier 9.43 ms `fixture_line_perf` miss in the build
report happened under a concurrent cargo invocation; it is a pre-existing timing budget in an
untouched crate, not a KU-win-026 regression.

## Comparison table

| Gate | Baseline (HEAD 16bf3b7) | KU-win-026 tree | Verdict |
|---|---|---|---|
| Test attributes | 767 `#[test]`, 3 ignored | 786 `#[test]`, 4 ignored | pass: +19 tests, no test removed; the one new ignore is the shaped golden regeneration test |
| Full suite | KU-win-025 reconciliation: 764 tests, 0 failures | 782 passed, 0 failed, exit 0 | pass |
| Existing assertions | - | `git diff` shows no removed assertion; `paint_plan_golden.rs` was refactored but the golden comparison is the same assertion | pass |
| Default layout/hit A/B oracle | 39 entries identical at KU-win-025 | `wrap_equivalence::default_hooks_reproduce_the_pre_change_layout ... ok` (3.8 MB fixture, 4 widths, 2 metrics, 2 reveals, hit sampling, incremental engine) | pass: default behavior byte-identical |
| Mock paint golden | `tests/golden/paint_plan.golden` committed | File unchanged; `paint_plan_matches_the_golden ... ok` | pass |
| `Cargo.lock` | - | +1 line: `kern-layout` added to `kern-shell`'s dependencies (dev-only testkit use); no version or package churn | pass: additive |
| GNU target | passed at KU-win-025 | exit 0, same windres warning | pass |
| Scope | - | 19 modified tracked files: 17 under `windows/crates/{kern-layout,kern-shell,kern-view}/**` + `windows/Cargo.lock`, plus `.swarm/program.md` (orchestrator). 3 new OWN files (`stops.rs`, `shaped.rs`, `paint_plan_shaped.golden`) | pass |

## Findings

### F-RR-001 - Build report overstates shaped-metrics `hit_spans` coverage

- **Severity:** S4 (informational)
- **Confidence:** high
- **Evidence:** `.swarm/units/KU-win-026/build/report.md` (headless validation) lists
  `line_runs`/`hit_spans`/`composition_paint` "under shaped metrics". The only shaped-metrics
  shell test is `windows/crates/kern-shell/tests/shaped.rs`, which asserts paint-run geometry and
  caret x; `grep -rn ShapedMetrics windows/crates/kern-shell/tests` returns only that file, and
  the find tests (`find.rs`) use `MockMetrics`.
- **Expected:** every validation claim in the report is backed by an assertion.
- **Actual:** no shaped-metrics assertion exercises `hit_spans`. Behavior is still exercised
  indirectly: `hit_spans` consumes the same `LineStops::x_at` that `stop_walk_agrees_with_line_boxes`
  and `seeded_shaped_plans_match_the_layout` verify, and the mock-metric find suite passes. No
  code defect - a report/wording gap.

### F-RR-002 - Untracked non-OWN paths in the working tree

- **Severity:** S4 (informational)
- **Confidence:** medium
- **Evidence:** `git status --porcelain` shows `?? windows/.swarm/` (scratch from KU-win-021/023,
  directory mtime 2026-12-08) and `?? windows/BRING-UP.md` (mtime 2026-12-11 00:21, after
  `build/report.md` at 2026-12-10 23:09). Neither appears in the unit diff and neither is listed
  in the build report.
- **Expected:** only OWN paths in the unit's workspace (`windows/crates/kern-*`, Cargo files,
  `.swarm/units/KU-win-026/**`).
- **Actual:** two untracked non-OWN paths exist in the tree. They are not part of the unit's
  change set and `BRING-UP.md` postdates the build report, so attribution to this unit is
  unlikely; flagged so a commit does not accidentally include them.

## Notes / accepted limits

- `LineStops` is materialized per caret/paint query (the atom cache avoids re-shaping, not
  re-walking). Performance, not correctness; documented as an open question in the build report.
- The GDI host changes are type-checked for `x86_64-pc-windows-gnu` only and were not executed
  (no Windows display). The pure helpers (`baseline_top`, `scale_for_dpi`, `guarded_height`) are
  unit-tested on the host.
- The shaped golden is new and locks current behavior; it does not independently prove the
  numbers. The differential stop-walk tests are the independent guard.

## Verdict

**pass-with-findings** - no regression found: previous suites pass with assertions intact,
default layout/hit behavior is unchanged (A/B oracle), `Cargo.lock` is additive, the GNU-target
check passes, and scope is clean for tracked files. Both findings are S4 bookkeeping
(report wording, untracked environment files), not code defects.
