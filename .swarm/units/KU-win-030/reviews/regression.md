# KU-win-030 regression review

Reviewer: regression reviewer (subagent)
Baseline: `6990695` (KU-win-029), changes are the uncommitted KU-win-030 working tree
Unit: readable-width insets (`kern-layout` -> `kern-view` -> `kern-shell`)
Reviewed: 2026-12-11

**Verdict: pass-with-findings** - no regression found. The two findings are
informational (S4): a report-accuracy omission and an API caveat, neither
affects the shipped behavior or any test.

## Comparison table

| # | Check | Expected | Observed | Result |
|---|---|---|---|---|
| 1 | Previous tests still pass, assertions intact, none weakened | No existing assertion removed or relaxed | Only `windows/crates/kern-shell/tests/settings_sheet.rs` changed among existing tests: two comments, one app width `400 -> 1000` with 3 added inset assertions, one assertion message reworded (`is not metric-owned` -> `must not rebuild metrics`, same `rebuilds == 0` expectation). Nothing removed or relaxed | pass (report note F-RR-001) |
| 2 | Goldens unchanged | No golden file modified; goldens still pass | `git status` shows nothing under any `tests/golden/`; `wrap_defaults.txt` last committed in `16bf3b7` and untouched; shell `paint_plan*.golden` pass in the full run | pass |
| 3 | Default path (inset 0) byte-identical to HEAD | Independently reproducible, not just self-consistent | Verified in both directions against a pristine HEAD copy (see below): HEAD reproduces the unchanged golden, current tree reproduces it too | pass |
| 4 | All previous suites pass (`--no-fail-fast`) | 0 failures, known flakes noted | `cargo test --workspace --no-fail-fast` exit 0: 65 `test result` lines, all `ok`, no `failures:` section. The known `kern-core` 8 ms perf flake did not reproduce | pass |
| 5 | No `Cargo.toml` / `Cargo.lock` change | Unchanged | `git status --porcelain` reports neither file; no new dev-dependency is needed by the new tests | pass |
| 6 | GNU-target check still passes | `cargo check --workspace --target x86_64-pc-windows-gnu` exit 0 | exit 0, only the pre-existing "no `windres`" warning. Extra: host `cargo clippy --workspace --all-targets -- -D warnings` exit 0 and `cargo fmt --all -- --check` exit 0 | pass |
| 7 | Scope: only OWN paths (+ orchestrator `program.md`) | No DENY path modified | 10 tracked modified paths: `.swarm/program.md` (orchestrator) and 9 under `windows/crates/{kern-layout,kern-view,kern-shell}`; 3 new `tests/insets.rs` in the same crates; untracked `.swarm/units/KU-win-030/` and git-ignored `windows/.swarm/scratch/*.log` (pre-existing scratch dir, `*.log` ignored) | pass |

## Findings

### F-RR-001 - S4 (informational) - confidence: high
The build report understates the changes to existing tests.

- Evidence: `.swarm/units/KU-win-030/build/report.md` says "no existing test was
  changed except two settings-sheet comments/assertions". The diff of
  `windows/crates/kern-shell/tests/settings_sheet.rs` also changes the app width
  of `the_readable_width_row_cycles_presets_and_off` from 400 to 1000 and adds
  three inset assertions.
- Expected: every change to an existing test is listed in the report.
- Actual: the width change is not mentioned.
- Impact: none on coverage - the test only gained assertions, and the
  "column wider than the window" case it used to exercise implicitly is covered
  by new tests (`a_column_wider_than_the_window_has_no_margin`,
  `a_resize_recenters_the_column`). It is a documentation accuracy issue.

### F-RR-002 - S4 (informational) - confidence: high
`LayoutView` reports the live inset while its wrapping comes from the last sync.

- Evidence: `windows/crates/kern-layout/src/engine.rs` - `LayoutView::inset()`
  returns `self.engine.inset`, `LayoutView::content_width()` derives from
  `engine.inset`, and `LayoutView::line()` sets `x: self.engine.inset`; but
  `LayoutEngine::set_inset` only sets `inset_dirty`, and the re-wrap happens in
  `sync`.
- Expected: a view built from the engine reports the state of the last sync
  (`LayoutEngine::width()` does), or the read-before-sync caveat is documented.
- Actual: between `set_inset` and the next `sync`, line boxes carry the new `x`
  but were wrapped at the old width.
- Impact: none in-tree - `EditorState::refresh_inset` marks the layout dirty and
  `apply` syncs before any layout is exposed, and the engine tests sync after
  `set_inset`. It is a trap for a future caller that reads the view early.

## Detail

### A/B oracle (independent verification, check 3)

Method: extracted `git archive HEAD windows` into
`.swarm/scratch/KU-win-030/head/`, then ran
`CARGO_TARGET_DIR=.swarm/scratch/KU-win-030/head-target cargo test -p kern-layout --test wrap_equivalence`
on that pristine HEAD tree.

- The golden (`windows/crates/kern-layout/tests/golden/wrap_defaults.txt`) is
  unchanged from HEAD (committed in `16bf3b7`, captured from pre-change
  `f4bd9fe`), so the same file guards both trees.
- HEAD copy: exit 0, `1 passed; 0 failed; 1 ignored`, 112.22 s. This proves the
  golden is faithful to HEAD (it is not a golden blessed from the changed tree).
- Current tree: the same test in the workspace run passed (105.30 s, log
  `.swarm/scratch/KU-win-030/workspace-test.log`). This proves the current
  default path reproduces HEAD.
- The digest covers every `LineBox` field including `x`, plus block ranges,
  total height, viewports, sampled hit testing with both affinities, engine
  views, and an edited engine re-sync. This is stronger than the unit's own
  `inset_zero_is_the_uninset_layout` test, which compares two constructors that
  share the same `content_width` helper and so is not fully independent.

### Full suite (check 4)

`cd windows && cargo test --workspace --no-fail-fast` (log
`.swarm/scratch/KU-win-030/workspace-test.log`): exit 0, 65 suites, all
`test result: ok`, 0 failed. This includes the new insets suites (11 layout,
11 view, 7 shell), the unchanged `wrap_equivalence` oracle, both shell paint-plan
golden suites and `settings_sheet`. No test was skipped or filtered.

### Scope (check 7)

Modified: `.swarm/program.md`, `kern-layout/src/{engine,hit,layout,lib}.rs`,
`kern-view/src/{command,state}.rs`, `kern-shell/src/{app,config}.rs`,
`kern-shell/tests/settings_sheet.rs`.
Added: `kern-layout/tests/insets.rs`, `kern-view/tests/insets.rs`,
`kern-shell/tests/insets.rs`.
No DENY path is touched (`windows/Cargo.toml`, `windows/Cargo.lock`, `kern-core`
and `kern-bench` are unchanged). `windows/.swarm/scratch/KU-win-030/*.log` is
untracked scratch matched by the repo's `*.log` ignore rule; the one unignored
file there (`debug_probe.rs`) predates this unit (2026-12-10).

## Verdict

**pass-with-findings.** The default path is independently confirmed identical
to HEAD, all 65 suites pass, goldens are untouched, no Cargo files changed, the
GNU-target check passes, and the diff stays inside the OWN paths. Only
informational notes remain (F-RR-001, F-RR-002).
