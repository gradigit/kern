# KU-win-031 regression review

Reviewer: regression subagent. Baseline: `074e708` (KU-win-030) plus the
KU-win-031 working tree, 2026-12-11. No repository file was modified by this
review; logs and scratch checks live under `.swarm/scratch/KU-win-031/`
(`regression-test.log`, `regression-check-gnu.log`, `regression-build-release.log`,
`config-compat/`).

## Comparison

| # | Check | Expected | Observed | Status |
|---|---|---|---|---|
| 1 | Previous tests pass, assertions intact | The accepted KU-win-030 baseline (942 tests per its reconciliation) is still present and green; test edits are justified adaptations | 974 tests pass = 942 + 32 new (10 `overlay` unit + 4 `config` unit + 18 `quick_open`). `kern_shell` lib went 55 -> 69. Only three previous test files changed: `file_lifecycle.rs` (+6/-1, exact effect vector gains the new `SaveConfig` for the saved path), `repro.rs` (+5, replay host handles `Effect::OpenPath`), `settings.rs` (+1, `..Config::default()`). No `#[test]` removed, no `#[ignore]` added, no assertion loosened | pass |
| 2 | Goldens changed only deliberately | `paint_plan.golden`, `paint_plan_shaped.golden` and the `wrap_equivalence` A/B golden unchanged | No golden file differs from `074e708` (`git diff 074e708 -- .../tests/golden/` empty). `paint_plan_golden`: 2 passed, 2 ignored (pre-existing regenerators). `wrap_equivalence`: 1 passed, 1 ignored (91 s) | pass |
| 3 | All previous suites pass | `cargo test --workspace --no-fail-fast` exit 0 | exit 0: 974 passed, 0 failed, 4 ignored (the pre-existing regeneration helpers), 66 result lines, no compiler warnings. No flake in this run; the report's intermediate quick-open failure is not reproducible | pass |
| 4 | `Cargo.toml`/`Cargo.lock` unchanged | Empty diff | Empty diff for `windows/Cargo.toml` and `windows/Cargo.lock` | pass |
| 5 | GNU-target check still passes | `cargo check --workspace --target x86_64-pc-windows-gnu` exit 0 | exit 0; only the pre-existing `windres` warning | pass |
| 6 | Scope | OWN paths only, plus the orchestrator's `.swarm/program.md` | Tracked: `.swarm/program.md` (orchestrator row) and `windows/crates/kern-shell/**` (OWN). Untracked: `.swarm/units/KU-win-031/`, `overlay.rs`, `quick_open.rs` (OWN). `windows/.swarm/` is pre-existing orchestrator scratch (newest file 2026-12-11 14:34, unit started 16:18), not produced by this unit | pass |
| 7 | Config backward compatibility | An old config without `recent_files` still loads | `Config::from_document` starts from `Config::default()` and only fills keys present in the document (`config.rs:318-344`), so a missing field keeps its default. Verified independently in `.swarm/scratch/KU-win-031/config-compat/` against the real `Config::load`: `{"version":1,"theme":"dark","font_size":16.0,"tab_width":4,"readable_width":null}` -> no warnings, `recent_files` empty, old fields intact; save/reload round-trips the new list; an unknown future key is ignored. `CONFIG_VERSION` stays 1 | pass |

## Findings

### F-RR-001 - S4 - high confidence - file opens/saves now write the settings file

- Evidence: `app.rs` `persist_recents` (line 2707) is called from `load_path`
  (line 1551) and `Event::Saved` (line 1292); `win32.rs` `Effect::SaveConfig`
  (line 966) shows a warning box when the write fails or no settings folder
  exists.
- Expected: at `074e708`, opening or saving a document only changed document
  state.
- Actual: whenever the recents list changes, the host synchronously writes the
  config; on an unwritable config or a missing settings folder the user gets a
  warning box on that open/save. This is required by the brief (recents are
  persisted) and is correct in principle - noted because it is a new
  user-visible side effect on the default path, not only in quick open.

### F-RR-002 - S4 - medium confidence - quick open does blocking filesystem I/O when it opens

- Evidence: `app.rs` `recent_items` calls `Path::exists()` for every recent;
  `build/report.md` documents that this happens once per open, never per
  keystroke.
- Expected: opening a picker is instantaneous.
- Actual: up to 20 synchronous stat calls on the UI thread. A disconnected
  network/mapped drive can stall the open for its timeout. Low impact for a
  20-entry list, but it is uninterruptible I/O in the UI path; would be S3 if
  network paths turn out to be common.

### F-RR-003 - S4 - high confidence - build report's suite count is off by one

- Evidence: `build/report.md` states "67 test suites, 974 tests passed"; the
  rerun log has 66 `test result:` lines (62 test binaries + 4 doc-test suites)
  and 974 passed tests.
- Expected: the report's gate numbers reproduce.
- Actual: the test total (974) matches exactly; the suite count does not (66,
  not 67).

## Notes

- The GDI drawing of the overlay is Windows-only and was not executed on this
  Linux host; it is covered by the GNU-target check only, the same limitation
  the build report declares. Everything else (overlay state machine, config,
  event routing, paint plan, modal stacking, recents) was exercised by the
  headless suite above.
- The default path is otherwise untouched: with quick open closed the paint-plan
  goldens are byte-identical and every pre-existing suite keeps its assertions.

Verdict: **pass-with-findings** - no regression; three S4 observations (0 S1/S2/S3).
