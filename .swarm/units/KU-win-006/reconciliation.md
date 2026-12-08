# KU-win-006 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | `cargo test` passes incl. reference forms, normalization, incremental invalidation, seeded differential | 175 tests, 0 failures; probe: 513 documents, 0 span violations; boundary repros are regression tests | complete |
| AC-3 | Bench runs with reference-link coverage | `inline_parse_ms` includes the fixed reference section (5 links + 2 images asserted); p50 ~0.38 ms | complete |
| AC-4 | clippy `-D warnings` and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | windows/crates/kern-core, kern-bench/src/bench.rs, .swarm only | complete |

## Review disposition
- Adversarial: verdict FAIL (2 S2, 3 S3, 1 S4). Both S2 boundary bugs fixed and verified with the original repros; normalization now mirrors pulldown via `unicase`; determinism and epoch contract fixed.
- Technical: accept with follow-ups (6 findings). Quadratic map rebuild fixed (cached in `BlockIndex`), normalization fixed, low-severity docs fixed.
- Regression: pass-with-findings. It confirmed the O(n²) path (now fixed) and the NBSP divergence (now fixed); no regression to earlier units.
- Brainstorm: next units inline cache, decoration model v1, viewport layout + UTF-16.

## Notes
- The fix subagent hit the runtime usage limit; the orchestrator completed the round and fixed its non-compiling test code. All work remains additive.
- Timing under external machine load stays diagnostic-only; the variance gate can fail on individual metrics.
- Deferred: decoration-model ancestor metadata (span tree) to its own unit.

Verdict: ACCEPTED.
