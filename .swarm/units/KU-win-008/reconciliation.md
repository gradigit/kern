# KU-win-008 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | tests: ancestry, links, tiling, caret reveal, seeded randomized | 224 tests, 0 failures; tiling verified over 27,096 fixture blocks, 2,040 structured, 8,000 random strings, 6,000 grammar docs, 4,000 sub-ranges; independent semantic oracle added | complete |
| AC-3 | clippy `-D warnings` and fmt clean | exit 0 | complete |
| AC-4 | No file outside OWN scope | kern-core + .swarm only | complete |

## Review disposition
- Adversarial: pass-with-findings (2 S3, 2 S4). Escape leak (S3) fixed as the S1 below; tautological property fixed with the oracle; merging documented and made stable; reference-definition hiding deferred.
- Technical: FAIL (1 S1, 1 S2, 2 S3, 4 S4). S1 escape leak fixed with repros; S2 span-path regression fixed (byte-identical spans, timing back to baseline); oracle added; S4s deferred.
- Regression: pass-with-findings (1 S4 span-path cost, fixed by the S2 work). Span-only output was byte-identical before and after.
- Brainstorm: next units KU-win-009 block-level decoration v2 and KU-win-010 conformance corpus + mutation gate; viewport display map as the parallel lane.

## Notes
- Documented deferred gaps: reference-definition hiding, container markers on continuation lines, node size/allocations, widget payload depth.
- Bench timing remains load-sensitive; the `inline_parse_ms` A/B (100 alternating passes) is the stronger evidence than any single run.

Verdict: ACCEPTED.
