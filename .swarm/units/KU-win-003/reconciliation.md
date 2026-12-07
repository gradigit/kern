# KU-win-003 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | `cargo test` passes incl. percentile, JSON, regression tests | 49 kern-bench unit + 7 CLI contract + 25 kern-core + 1 fixture + 3 randomized = 85 tests, 0 failures; clippy `-D warnings` and fmt clean | complete |
| AC-3 | Human table with fixture SHA-256, environment, p50/p95/p99 | table output verified; fixture sha256 b353c617164b... | complete |
| AC-4 | `--json` valid JSON with schema version, fixture, environment, runs, per-metric stats, verdict | schema v2, `measurement_mode: library-warm`, parse_events 423212, gate verdict present | complete |
| AC-5 | `--baseline` regression detection + `--save-baseline`, non-zero on regression/gate failure | save/compare round trip PASS; exit codes 0/1/2 covered by integration tests; under external load the gate correctly exits 1 | complete |
| AC-6 | No file outside OWN scope modified | `git status`: only `windows/crates/kern-bench/**`, `windows/Cargo.lock`, `.swarm/**` | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S2, 3 S3, 3 S4) - all accepted findings fixed (n>=3 gate, baseline gate validation, run caps, NaN handling).
- Technical: pass-with-findings (1 S2, 7 S3, 6 S4) - accepted findings fixed (baseline comparability, noise-aware regression, integration tests, metric enum).
- Regression: pass-with-findings (no S1/S2) - kern-core byte-identical to 9703a1b; Cargo.lock additive; 4/5 metrics comparable within noise; parse_events restored; rope_build comparability documented.
- Brainstorm: next units KU-win-004 (bench statistics) and KU-win-005 (process-level harness).

## Notes
- The variance gate can fail under external machine load; that is correct behavior, not a regression. `--max-cv` exists for diagnostic runs and never bypasses n>=3.
- `rope_build_ms` is a warmed batch mean (~1.0 ms), not KU-win-001's process-cold ~3 ms; never mix them in one table.

Verdict: ACCEPTED.
