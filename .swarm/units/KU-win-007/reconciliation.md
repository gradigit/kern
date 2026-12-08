# KU-win-007 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | tests: hit equivalence, single-block invalidation, definition invalidation, seeded randomized | 4 cache tests + 179 total, 0 failures; randomized 300 edits compares cached vs uncached and asserts bounded size | complete |
| AC-3 | bench reports cached vs uncached sweep | `inline_cache_hit_ms` 0.008-0.012 ms vs `inline_parse_ms` 0.61-0.68 ms (~50-80x); load-affected | complete |
| AC-4 | clippy/fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-core, kern-bench/src/bench.rs, .swarm | complete |

## Review disposition
- Adversarial, technical, regression, brainstorm: **PENDING**. The subagent quota was exhausted ("free usage limit reached"), so this unit was implemented and self-checked by the orchestrator only.

## Notes
- Provisional acceptance: re-run the review fan-out before treating this as final.
- Cache eviction is clear-on-full; LRU only if measurements justify it.

Verdict: PROVISIONAL ACCEPT (review pending).
