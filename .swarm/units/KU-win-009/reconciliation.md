# KU-win-009 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | tests: decorate_block tiles all 13 block kinds, reveal flips, definitions never revealed, task boxes, table delimiter, fence reveal, seeded randomized | 248 tests, 0 failures; block_decoration 23 tests incl. under-hiding, reveal-range equality, CRLF affinity, tab, `[TODO]`, code-span ownership, two scaling tests | complete |
| AC-3 | clippy `-D warnings` and fmt clean | exit 0 | complete |
| AC-4 | No file outside OWN scope | kern-core + .swarm only | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S2, 2 S3, 3 S4). S2 over-hiding of non-definition lines fixed; indentation and tabs fixed; multi-line continuation fixed; property counterexamples added; table pipe lexing deferred.
- Technical: changes requested (3 major, 9 minor). All three majors fixed and re-measured: definition scan 3.05 s -> 10.6 ms, table merge 39.1 ms -> 1.3 ms, indentation claims fixed. Task box state and role cleanup done.
- Regression: pass-with-findings (S4 only). Inline A/B byte-identical over 39,111 blocks / 485,776 caret runs; 242 tests at review time, all previous present.
- Brainstorm: next units conformance corpus + mutation gate, then viewport display map.

## Notes
- Deferred: tab-aware block scanner (a separate block-model unit), shadowed duplicate definitions, table code-span lexing, decoration cache/display map.
- Scratch under `.swarm/scratch/` is ~1.1 GB and intentionally left for the user's later cleanup.

Verdict: ACCEPTED.
