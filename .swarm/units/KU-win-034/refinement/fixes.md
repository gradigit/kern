# KU-win-034 finding triage (2026-12-12)

## Accepted (fix now)
- **F-TR-001 (Major, reproduced)** `windows/crates/kern-shell/tests/shell_bench.rs` keys its fixture path on pid only, so parallel tests truncate/rewrite the same file (failed 2 of 5 parallel runs, always passes alone). Fix with the existing `AtomicU64` suffix pattern and re-run repeatedly.
- **F-AR-001 / F-TR-004 (S3)** Appended latency CSV is not monotonic across launches: each `LatencyLog::open` resets its `Instant` epoch, contradicting the report. Fix the timestamp basis (wall-clock-derived or a session column) and correct the report.
- **F-AR-002 (S3)** Two app instances sharing `KERN_LATENCY_LOG` race rotation (`bytes` counter stale, `.1` renamed under the other handle) and silently lose rows. Fix with safe append/cap semantics or document and guard single-instance use.
- **F-AR-003 / F-TR-003 (S3)** The `open` phase excludes file read + decode although `Phase::Open` documents them; the dominant cost on the 3.8 MB fixture is only in the enclosing event row. Fix the phase boundaries.
- **F-AR-004 / F-TR-002 (S3)** Nested rows double-count (`event` encloses every phase; `replace_one`/`replace_all` appear as both `find` and `edit`) with no inclusive/exclusive marker. Add a marker or stop nesting.
- **F-AR-005 / F-TR-010 (S3)** `shell-bench` has no variance gate despite the README invoking "the harness's variance gate"; `--runs 1` prints `cv_pct: 0` as if perfectly stable. Add the gate and honest single-run output.
- **F-AR-006 (S3)** The claims template alone permits a `verified` Windows-app claim from a single headless `shell-bench` run (its only example is headless, and the N>=50 floor lives only in the README). Put the floor and evidence-class rules in the template.
- **F-TR-011 (Minor)** `BRING-UP.md` wrongly says both known flakes are excluded from Windows CI (only `kern-bench` is) and repeats a pid issue fixed in KU-win-032. Correct it.
- **F-TR-005/006/009/013 (Minor/Trivial)** Silent `from_env` failure, rotation-failure stall/loss, duplicated stats/env helpers between shell-bench and kern-bench, CLI inconsistencies.
- **F-AR (S4)** PowerShell 5.1 `>` produces UTF-16 JSON, script paths contradict the stated `windows/` cwd, an unopenable log path fails silently, and the tests are shape-only (a timer stuck at zero passes) - add a value-range assertion.

## Deferred
- GDI paint/present instrumentation and a latency CSV report reader - first bring-up patch.
- DWrite style seam, overlay mouse rows, New document, custom palette editor, images/math/Mermaid - later units.

## Rejected
- None.
