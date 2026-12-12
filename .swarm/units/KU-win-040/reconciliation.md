# KU-win-040 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | `cargo test --workspace --no-fail-fast` passes with no weakened tests | 1,205 tests, 0 failures | complete |
| AC-3 | `last_reparse_range` exposed, conservative and tested | contract oracle in deterministic + randomized loops; 93,588 edits across six structured documents showed no under-report | complete |
| AC-4 | Bounded audit + suffix shift; verifier repros and seeds still pass | seeds 616/54/2452/F-VF-001 pass; 50k+25k sync sweeps pass; seed 1709 fails on pre-039 baselines too | complete |
| AC-5 | A/B not worse on 3.8 MB; large-document edit cost restored while memory stays improved | one-block 0.091 ms (2,999.9x gate); 37.9 MB one-block 3.005 ms vs 87.385 ms pre-039; mixed 2,863 cmd/s; engine 89.7 MB, state 107.6 MB | complete |
| AC-6 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-7 | No file outside OWN scope | kern-core, kern-layout (+ .swarm/wiki bookkeeping) | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S4). The reparse contract held under an independent oracle; the S4 test assertion was added.
- Technical: changes requested (1 High, 1 Medium, lows). The view path was still widened to the whole document for a caller map (167 ms, 13,561 blocks rebuilt); it is now bounded (4.1-4.3 ms, 31 rebuilt) with a regression test. Contract text and oracle corrected.
- Regression: pass-with-findings (2 S4). No regression; one-block 4.48 -> 0.09 ms, mixed 566 -> 2,687 cmd/s, 37.9 MB 124.5 -> 3.5 ms, memory unchanged.
- Brainstorm: not run for this internal optimization unit; open questions recorded in the build report.

## Notes
- Remaining: O(n) suffix shift (~3 ms at 37.9 MB), multi-edit batches (~398 ms for 16 edits), whole-document re-key on a definitions stamp change, and the pre-existing seed 1709 divergence.
- The `kern-bench` timing flake is pre-existing and untouched.

Verdict: ACCEPTED.
