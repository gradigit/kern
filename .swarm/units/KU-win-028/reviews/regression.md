# KU-win-028 regression review

Reviewer: regression reviewer subagent (SubQ Savant 1.4 Free)
Date: 2026-12-11
Baseline: `7568171` "Add persistent settings and theme model (KU-win-027)"
Scope reviewed: working tree of `~/Projects/kern` (KU-win-028 changes)

## Method

- `git status --porcelain`, `git diff --stat`, `git log --oneline -3`.
- Full diff of every modified file; search for removed `#[test]` / assertion lines.
- `git status` / `git diff` on the golden directories and `windows/Cargo.{toml,lock}`.
- `cd windows && cargo test --workspace --no-fail-fast` (exit 0). Log:
  `.swarm/scratch/KU-win-028/regression-test.log`.
- `cd windows && cargo check --workspace --target x86_64-pc-windows-gnu` (exit 0).

## Findings

None.

No regression was found: no pre-existing test, assertion, golden, manifest or lockfile was
changed, every suite passes, and the GNU-target check still succeeds.

Observations (not findings, no action required for this unit):

- `PaintPlan` (a public struct with public fields) gained the `sheet: Option<SheetPaint>` field.
  This is source-compatible for readers and for `..Default`-style construction, but would break
  an external crate that constructs `PaintPlan` with a full struct literal. There is no such
  constructor inside this workspace (the only construction site is `App::paint_plan`), so nothing
  in the repo breaks; relevant only if `kern-shell` is ever consumed outside this workspace.
- The build report says "60 suites"; the run produced 59 test targets (55 `Running` + 4
  `Doc-tests`). All of them passed, so this is a counting detail in the report, not a test gap.
- The known `kern-bench cli_contract` timing flake did not reproduce in this run (0 failures).
- `windows/.swarm/` is untracked, but every file in it predates this unit (Dec 8 - Dec 11 02:50,
  before the KU-win-028 brief at 03:45): it is earlier units' local scratch, not created here.

## Comparison table

| # | Check | Baseline (7568171 / KU-win-027) | KU-win-028 | Status |
|---|---|---|---|---|
| 1 | Previous tests pass, assertions intact | 834 tests, 0 failures (KU-win-027 reconciliation) | 856 passed, 0 failed, 4 ignored; delta is exactly +22 (7 new unit + 15 new integration). No existing test file modified; no removed `#[test]` or assert lines in the diff. | pass |
| 2 | Goldens unchanged or deliberately updated | `paint_plan.golden`, `paint_plan_shaped.golden`, kern-layout and kern-core goldens tracked | No golden file modified (`git status` clean for every golden dir). The golden renderer serializes width/height/palette/find/lines only and the sheet is closed in those scenarios, so no golden drift is possible. | pass |
| 3 | All previous suites pass (`--no-fail-fast`) | all suites ok (known kern-bench timing flake on loaded machines) | `cargo test --workspace --no-fail-fast` exit 0: 856 passed / 0 failed / 4 ignored across 59 targets. The 4 ignored tests are the pre-existing regeneration tests (kern-core 1, kern-layout 1, kern-shell 2); the new tests are not ignored. Known flake did not occur. | pass |
| 4 | Cargo.toml / Cargo.lock unchanged or additive | last touched by 7568171 | Both byte-identical to HEAD (no diff, no untracked change). No dependency added or removed. | pass |
| 5 | GNU-target check still passes | KU-win-027 AC-2 passed with the pre-existing `windres` warning | `cargo check --workspace --target x86_64-pc-windows-gnu` exit 0; only the same pre-existing `windres` warning. | pass |
| 6 | Scope: only OWN paths (+ orchestrator program.md) | - | Modified: `windows/crates/kern-shell/src/{app,gdi,lib,paint,win32}.rs`; new: `windows/crates/kern-shell/src/settings_sheet.rs`, `windows/crates/kern-shell/tests/settings_sheet.rs`; plus `.swarm/program.md` (orchestrator) and the unit dir `.swarm/units/KU-win-028/`. Scratch writes are gitignored under `.swarm/scratch/KU-win-028/` (`target/tmp` for the shared helper), never `/tmp`. No file outside OWN. | pass |

Evidence summary:

- `git diff --numstat`: 368 insertions, 9 deletions over 6 tracked files. The 9 deleted lines are
  all replacement context: 1 status row in `.swarm/program.md`, 1 import line in `app.rs`, 1
  re-export line in `lib.rs`, and 6 lines in `win32.rs` (the VK import line, three `find_open`
  comment lines, the `find_open` local and the `if find_open ||` condition). No test or
  assertion text was removed.
- `grep -c '#\[test\]'`: 7 in `src/settings_sheet.rs`, 15 in `tests/settings_sheet.rs`.
- kern-shell lib: 47 passed (40 pre-existing + 7 new); `tests/settings_sheet.rs`: 15 passed.
- 4 ignored tests in the whole workspace, all pre-existing regeneration tests.

## Verdict

**pass**
