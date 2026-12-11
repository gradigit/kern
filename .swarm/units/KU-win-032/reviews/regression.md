# KU-win-032 regression review

Reviewer: regression subagent. Baseline: `6b652e2` (KU-win-031, accepted) plus
the KU-win-032 working tree, 2026-12-12. No repository file was modified by
this review; logs live under `.swarm/scratch/KU-win-032/`
(`regression-tests.log`, `regression-check-gnu.log`).

## Comparison

| # | Check | Expected | Observed | Status |
|---|---|---|---|---|
| 1 | Previous tests pass, assertions intact; the quick-open Picker refactor preserves behavior | The accepted KU-win-031 suite (986 tests per its reconciliation) still exists and is green, with no assertion loosened, and quick open behaves as at `6b652e2` | No test file changed: `git diff 6b652e2 -- '*.rs'` has no `#[test]`, `#[ignore]` or `assert` line added/removed. Rerun: 1010 passed = 986 + 24 new (10 `outline` unit + 14 `tests/outline.rs`). Hunk-by-hunk comparison of the quick-open paths against `6b652e2`: every `PickerKind::Files` branch is the baseline code (open early-return, Ctrl+P toggle, accept -> `OpenPath`, cancel, footer/empty messages, `clear_recents` while open, cancel on document open); the only behavior change is the deliberate Ctrl+Shift+O rebinding (F-RR-001) | pass |
| 2 | Goldens changed only deliberately | No golden differs unless intended | `git diff 6b652e2` is empty for `kern-shell/tests/golden`, `kern-core/tests/golden` and `kern-layout/tests/golden` (`paint_plan`, `paint_plan_shaped`, `spec_golden`, `wrap_defaults`). The 4 `#[ignore]`d tests are the same pre-existing regeneration helpers | pass |
| 3 | All previous suites pass (`--no-fail-fast`) | `cargo test --workspace --no-fail-fast` exit 0 | exit 0: 67 result lines (63 test binaries + 4 doc-test suites), 1010 passed, 0 failed, 4 ignored (pre-existing regenerators). No compiler warnings in the log. The known pid-dependent quick-open test `reopening_after_a_filter_starts_at_the_first_row` passed in this run | pass |
| 4 | `Cargo.toml`/`Cargo.lock` unchanged | Empty diff | Empty diff for `windows/Cargo.toml` and `windows/Cargo.lock` | pass |
| 5 | GNU-target check still passes | `cargo check --workspace --target x86_64-pc-windows-gnu` exit 0 | exit 0; only the pre-existing `windres` resource-compiler warning | pass |
| 6 | Scope | OWN paths only, plus the orchestrator's `.swarm/program.md` | Tracked: `.swarm/program.md` (unit row) and `windows/crates/kern-shell/src/{app,gdi,lib,overlay,paint,win32}.rs` (OWN). Untracked: `.swarm/units/KU-win-032/`, `src/outline.rs`, `tests/outline.rs` (OWN). No `kern-view`, `kern-core`, `kern-layout` or manifest change. `windows/.swarm/` is pre-existing orchestrator scratch (newest file 2026-12-11 14:34; this unit started 2026-12-12 01:51) | pass |

## Findings

### F-RR-001 - S4 - high confidence - Ctrl+Shift+O changed from Open to Outline

- Evidence: at `6b652e2`, `shell_shortcut` matched `Key::Char('o' | 'O')` to
  `ShellAction::Open` regardless of Shift; now the `key.modifiers.shift` arm
  returns `ShellAction::Outline` before it (`app.rs`). The new test
  `the_shortcut_table_keeps_ctrl_o_and_adds_ctrl_shift_o` pins both chords.
- Expected: Ctrl+Shift+O opened the file dialog (an accidental alias of
  Ctrl+O at the baseline).
- Actual: Ctrl+Shift+O opens the outline; Ctrl+O still opens the file dialog.
  Deliberate, documented and tested - recorded because an existing chord
  changed meaning.

### F-RR-002 - S4 - high confidence - `App::quick_open()` stops reporting the overlay while the outline page is open

- Evidence: `quick_open()` now returns `None` unless `picker.kind == Files`;
  `outline()` is the complementary accessor. Every in-tree consumer
  (`win32.rs` key dispatch, link cursor, `modal_open`, the composition window)
  checks both.
- Expected: at the baseline `quick_open()` was the single "is the list overlay
  open" accessor.
- Actual: an embedder polling only `quick_open()` would miss an open outline.
  Not a test regression - the split is documented on both accessors - but an
  API semantic change for out-of-tree callers.

### F-RR-003 - S4 - high confidence - the known pid-dependent quick-open flake is still present

- Evidence: `tests/quick_open.rs::scratch_dir` embeds `std::process::id()` in
  the path; the filter haystack is `label + " " + detail` and the detail is
  that directory. When the pid contains a `9`, the query `row-09` matches
  every `row-XX.md` as a subsequence and `filtered()` becomes `[0..=9]`
  instead of `[9]`.
- Expected: the accepted baseline's known flake stays noted, neither silently
  fixed nor newly introduced.
- Actual: unchanged by this unit (the file is untouched) and it passed in this
  run. The build report defers a fix (e.g. typing `row-09.md`) to a separate
  maintenance unit.

## Notes

- Windows-only code (GDI overlay drawing, Win32 message plumbing) is
  type-checked through the GNU target only, not executed on this Linux host -
  the same limitation the build report declares. The new `win32.rs` calls
  (`outline()` in key dispatch, link cursor and `modal_open`) compile for the
  GNU target.
- Suite count: 67 result lines (63 binaries + 4 doc suites) matches the build
  report's "67 test targets: 1010 passed; 0 failed; 4 ignored".
- The outline is a pure read of the block index; no document content is
  changed by opening or accepting it (asserted by the randomized test and by
  `ctrl_shift_o_opens_and_escape_closes_without_touching_the_document`).

Verdict: **pass-with-findings** - no regression; three S4 observations
(0 S1/S2/S3).
