# KU-win-003 finding triage (2026-12-07)

## Accepted (fix now)
- **F-AR-001 (S2)** `--runs 1` must not pass the variance gate. Require n >= 3 for a PASS; below that the gate fails with an explicit reason (and document it).
- **F-TR-001 / F-AR-002 / F-TR-005 (S2/S3)** Baseline comparability and validation order:
  - Validate the baseline BEFORE running the benchmark (fail fast, exit 2).
  - Reject a baseline whose `tool`, `schema_version`, fixture SHA-256, edit count, or edit seed differ.
  - Reject a baseline whose variance gate did not pass or whose equivalence check was not ok.
  - `--save-baseline` must not write a baseline from a failed-gate/failed-equivalence run (exit 1, no file), or must mark it invalid and refuse to compare it later.
- **F-TR-002 / F-RR-003 (S3)** Regression decision must be noise-aware: only compare against a baseline whose own gate passed, and require the p50 delta to exceed both the threshold and a pooled-noise term (e.g. baseline CV + current CV). Document that this is a heuristic, not a significance test (bootstrap CI deferred).
- **F-TR-003 / F-AR S4 (S3/S4)** Non-finite values: a NaN/inf CV must FAIL the variance gate; a NaN/inf p50 must be treated as an error, not a pass.
- **F-AR-003 (S3)** Bound `--runs` (e.g. max 10,000) and exit 2 with a clear message instead of panicking.
- **F-AR-004 (S3)** Cap batch repetitions so a zero-duration measurement cannot loop forever; error out instead.
- **F-RR-002 (S3)** Restore `parse_events` in both the human table and JSON.
- **F-TR-004 (S3)** Add integration tests for the exit-code contract (0/1/2) and for `--json` combined with `--baseline` / `--save-baseline`.
- **F-TR-006 (S3)** Remove the parallel-array invariant between metric names and sample order: use one source of truth (e.g. a struct or enum with a name method) so a reorder cannot mislabel metrics.
- **F-TR-007 (S3)** `--threshold` without `--baseline` is an error (exit 2), not silently ignored.
- **F-TR S4** Handle broken-pipe gracefully; record batch repetition counts; document the JSON compatibility policy; record that warm/cold mode is not implemented (a `measurement_mode: "library-warm"` field is enough); document that machine identity is recorded but not enforced in v1.
- **F-RR-001 (info)** Document that the new `rope_build_ms` is a batch mean (~1.05 ms), not the process-cold first-allocation number (~3 ms) from KU-win-001; the two must never be mixed in one table.

## Deferred (next units)
- Bootstrap CI, Mann-Whitney, p95 tail gate at n>=30 → KU-win-004 (bench v2 statistics).
- Process-level cold/warm open, first paint, typing latency, cross-editor roster → KU-win-005.

## Rejected
- None.
