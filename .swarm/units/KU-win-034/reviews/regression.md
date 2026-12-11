# KU-win-034 regression review

- Unit: KU-win-034 - bring-up readiness packet (latency log, shell bench, claims template, BRING-UP rewrite)
- Role: regression reviewer (subagent)
- Baseline: `97d3c0e` "Add command palette (KU-win-033)" (accepted)
- Tree under review: baseline + uncommitted KU-win-034 changes in `windows/`
- Environment: Linux host, headless (`MockMetrics`); the Win32 host is type-checked through the GNU target only
- Date: 2026-12-12

## Findings

None. No regressions were found (`F-RR`: no entries).

The change is additive instrumentation and tooling: no existing test, golden, or
public behavior was altered. Every check below is pass.

## Checks

### 1. Previous tests still pass with assertions intact; no test weakened

- No tracked test file changed: `git diff --stat -- windows/crates/kern-shell/tests`
  is empty, and the whole review diff contains no changed `assert*`, `#[test]`
  or `#[ignore]` line (`git diff -U0 | grep -E '^[-+].*(assert|#\[test\]|#\[ignore\])'`
  is empty). `tests/common/` is untouched too.
- The only new tests are untracked additions: `tests/latency.rs` (2),
  `tests/shell_bench.rs` (4), `tests/benchmarks_packet.rs` (3), the
  `latency.rs` unit module (9) and the `shell-bench` bin unit tests (7) = 25.
- Count cross-check: KU-win-033's reconciliation records 1,045 passing tests;
  this run reports **1,070 = 1,045 + exactly the 25 new ones**, and
  **72 test targets = 68 + the 4 new targets**. A dropped or disabled existing
  test would break that arithmetic.

### 2. Behavior unchanged with the latency log off

- Differential test evidence: `tests/latency.rs::the_log_does_not_change_what_the_app_does`
  passes. Two identically opened apps - one with a `LatencyLog`, one without -
  receive the same 17-event script, and after every event the test asserts
  equal `Effect` vectors, equal `PaintPlan`, equal document text, equal caret
  offset and equal dirty flag.
- Goldens unchanged: `git status --porcelain -- windows/crates/kern-shell/tests/golden`
  is empty, and `tests/paint_plan_golden.rs` passes (2 passed, 2 ignored
  regeneration helpers).
- Code inspection of the `app.rs` wrappers: when detached, `latency_start()`
  is `self.latency.as_ref().map(...)` -> `None` (no clock is read) and
  `latency_record` is a no-op. Each wrapper calls exactly the same operation as
  before (`state.apply` with the identical `Command`, or the identical inner
  function); `handle` short-circuits to the old dispatch body via
  `handle_event`. No event variant, command, or data flow changed.
- The win32 host attaches the log only through `LatencyLog::from_env()`, which
  is `None` for an unset/empty/unopenable path, so the default host path is the
  same `App` with `latency: None`.

### 3. All previous suites pass (`--no-fail-fast`)

`cargo test --manifest-path windows/Cargo.toml --workspace --no-fail-fast`:

- 72 test binaries, **1,070 passed, 0 failed, 4 ignored**, exit 0.
- The 4 ignored are the pre-existing golden regeneration helpers
  (`regenerate_spec_golden`, `regenerate_wrap_defaults`,
  `regenerate_paint_plan_golden`, `regenerate_shaped_paint_plan_golden`), not
  disabled coverage.
- Known flakes (documented `kern-bench cli_contract`, pid-dependent quick-open
  test) did not fail in this run; both appeared and passed.
- New suites included and green: `tests/latency.rs` 2/2,
  `tests/shell_bench.rs` 4/4, `tests/benchmarks_packet.rs` 3/3,
  `latency::tests` 9/9.

### 4. `Cargo.lock` change is the single `sha2` edge; no version churn

- `git diff windows/Cargo.lock` is exactly one added line: `"sha2",` in the
  `kern-shell` dependency list.
- `sha2` is already in the lock as one package (`0.10.9`, pulled by
  `kern-bench`); the lock has a single `sha2` entry and no version/checksum line
  changed. `windows/crates/kern-shell/Cargo.toml` adds only `sha2 = "0.10"`.

### 5. GNU-target check still passes

`cargo check --manifest-path windows/Cargo.toml --workspace --target x86_64-pc-windows-gnu`:
exit 0. The only output is the pre-existing "no `windres` resource compiler"
warning (missing resource compiler on this host, not a lint or an error).

### 6. Scope: only OWN paths modified (plus orchestrator `program.md`)

Tracked modifications: `.swarm/program.md` (orchestrator, allowed),
`windows/BRING-UP.md`, `windows/Cargo.lock`,
`windows/crates/kern-shell/Cargo.toml`, `src/app.rs`, `src/lib.rs`,
`src/win32.rs` - all OWN. New files: `src/latency.rs`, `src/bin/shell-bench.rs`,
`tests/{latency,shell_bench,benchmarks_packet}.rs`, `windows/benchmarks/**` -
all OWN. No file outside OWN scope changed.

## Comparison table

| Area | Baseline (`97d3c0e` / KU-win-033) | KU-win-034 tree | Result |
|---|---|---|---|
| Workspace tests | 1,045 passed (KU-win-033 reconciliation) | 1,070 passed, 0 failed, 4 ignored (72 targets) | PASS - +25 new, none lost |
| Test assertions / files | - | no tracked test or assert line changed | PASS |
| Golden files | - | byte-identical (no diff); golden tests pass | PASS |
| Default path (log off) | plain `App` | plain `App` (`latency: None`), differential test proves equal effects/paint/text/caret/dirty | PASS |
| `windows/Cargo.lock` | - | +1 line (`sha2` edge); no version churn | PASS |
| `windows/Cargo.toml` (workspace) | - | no diff | PASS |
| GNU `cargo check` | pass | pass (pre-existing windres warning) | PASS |
| Scope | - | OWN paths + orchestrator `program.md` | PASS |

## Notes (not findings)

- `windows/.swarm/scratch/KU-win-034/{shell-bench.json,shell-bench.err,test.log}`
  are untracked local scratch from this unit's runs (`*.log` is gitignored; the
  JSON/ERR are not). They are not deliverables and are not part of the change
  set - do not stage them.
- The `shell-bench` numbers in `build/report.md` match the saved
  `shell-bench.json` (e.g. `command_mix_ms` p50 376.38 / p95 386.29), so the
  report's diagnostic table has provenance.
- The latency log is opt-in and diagnostic; with the log attached,
  `paint_plan(&self)` writes rows through interior mutability. That is the
  intended instrument, not a change to the default path.

## Verdict

**pass** - all six regression checks pass: existing tests and goldens are
intact, the detached-log path is behavior-identical (differential test plus
code inspection), the full workspace suite is green, the lock change is the
single existing `sha2` edge, the GNU target still checks, and only OWN paths
were modified.
