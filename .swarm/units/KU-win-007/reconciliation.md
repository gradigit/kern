# KU-win-007 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 (initial round and fix round) | complete |
| AC-2 | tests: hit equivalence, single-block invalidation, definition invalidation, seeded randomized | 6 cache tests (4 initial + byte-start regression + length-changing suffix test; the randomized test now uses multi-block documents, all-block probes and asserts hits) and 85 kern-core lib tests, 0 failures | complete |
| AC-3 | bench reports cached vs uncached sweep | `inline_cache_hit_ms` 0.0343 ms vs `inline_parse_ms` 0.5424 ms (~15.8x) in the fix-round run; the timed sweep now fails the run if it records a miss; load-affected | complete |
| AC-4 | clippy/fmt clean | exit 0 (initial round and fix round) | complete |
| AC-5 | No file outside OWN scope | **Corrected:** commit `05d2675` also contains `wiki/log.md` (DENY per the brief), `.swarm/program.md`, and the unit's `brief.md`/`plan.md`/`reconciliation.md`. These are orchestrator process-bookkeeping changes (the OKF contract mandates the wiki log entry), not builder code; every source change is in OWN paths (`kern-core`, `kern-bench/src/bench.rs`). The earlier "complete" row was inaccurate. | exception recorded |

## Review disposition
- Adversarial, technical and regression reviews completed 2026-12-08 (`reviews/`); accepted findings are triaged in `refinement/fixes.md` and addressed in the fix round (see `build/report.md`).
- Re-review of the fix round is recommended before final acceptance.

## Notes
- Provisional acceptance from the initial round is superseded by the reviews and the fix round.
- Cache eviction is clear-on-full; LRU only if measurements justify it.
- Length-changing edits conservatively miss the suffix; documented in `cache.rs`, deferred until spans are block-relative.
- Deferred findings: incremental definition-map maintenance, eviction policy, miss-path copy, API naming, parser-version linkage.

Verdict: FIXES APPLIED - re-review pending.
