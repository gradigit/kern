# KU-win-004 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | `cargo test` passes incl. boundary cases, seeded invariant, empty/start/end/multi-block/fence | 118 tests, 0 failures; adversarial repros are regression tests; differential oracle vs pulldown-cmark over 56 documents with a frozen 3-entry allowlist; 8,000 seeds x 150 edits post-fix with no divergence | complete |
| AC-3 | `incremental_reparse_ms` in bench and substantially below `parse_ms` | true nearest-midpoint paragraph edit: 0.106 ms vs 28.33 ms = 268.5x; worst case (100k-item no-blank-line list) 68.46 ms vs 66.62 ms = 1.03x documented | complete |
| AC-4 | clippy `-D warnings` and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | git status: kern-core, kern-bench/src/bench.rs+main.rs, .swarm only | complete |

## Review disposition
- Adversarial: verdict FAIL with 2 S1 + 1 S3. Both S1s fixed (convergence predicate, safe-boundary assumption), all five repros now regression tests, worst case documented honestly. Re-verified with a 8,000-seed fuzz harness.
- Technical: accept with follow-ups (16 findings). External-oracle gap fixed with the pulldown-cmark differential test; scanner deviations fixed; container-checkpoint performance and block-model v2 deferred.
- Regression: pass-with-findings. Benchmark true-midpoint and metric assertion fixed; numbers comparable.
- Brainstorm: next units U1 inline parser + spans, U2 viewport layout cache with UTF-16.

## Notes
- The 268x ratio is the well-behaved fixture case; edits inside long lists/quotes can approach a full rebuild until checkpointing lands.
- The one earlier `cli_contract` failure did not reproduce in three subsequent full runs (timing-sensitive, outside this unit).

Verdict: ACCEPTED.
