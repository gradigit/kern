# KU-win-011 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | tests: parse_tree hit identity, cached decoration equivalence, invalidation, span API unchanged, seeded randomized | 263 tests, 0 failures; unshadowing epoch repro; interleaving test asserts decoration misses > 0; span dump A/B byte-identical (sha256 e5b38d15...) | complete |
| AC-3 | bench reports cached vs uncached decoration | `decoration_uncached_ms` 2.257 ms vs `decoration_cache_hit_ms` 1.108 ms (2.04x); `inline_tree_parse_ms` 0.603 vs `inline_parse_ms` 0.447 (cold tree fold ~1.35x, now measured) | complete |
| AC-4 | clippy `-D warnings` and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-core, kern-bench/src/bench.rs, .swarm (program.md orchestrator bookkeeping) | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S3, 2 S4). The epoch staleness counterexample was fixed with `DefinitionMap::identity()` in the cache key; the test-warming and bench-framing nits were fixed.
- Technical: accept with minor issues (1 Low epoch issue + 2 nits). All addressed.
- Regression: pass-with-findings (2 S4). Span output and uncached decoration byte-identical; cold-miss cost increase documented.
- Brainstorm: next units display map + UTF-16 (strategic), Windows shell M0, cache refinements runner-up.

## Notes
- The ~2x cached-decoration win applies to warm re-renders; population cost is excluded by construction and documented.
- Deferred: byte-budget eviction, viewport pinning, block-relative ranges, `CacheStats`.

Verdict: ACCEPTED.
