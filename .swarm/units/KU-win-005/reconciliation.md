# KU-win-005 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | `cargo test` passes incl. block model, inline constructs, seeded span invariants | 146 tests, 0 failures; autolink overlap repros are regression tests; tiling oracle over golden docs + 2,000-string fuzz; block model incremental == full over 54,000 edits | complete |
| AC-3 | `inline_parse_ms` metric present | stratified 200-block sample across block kinds, p50 0.38 ms (load-sensitive 0.25-0.53), variance gate PASS | complete |
| AC-4 | clippy `-D warnings` and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | git status: kern-core, kern-bench/src/bench.rs, .swarm only | complete |

## Review disposition
- Adversarial: verdict FAIL (1 S2, 1 S3, 1 S4). S2 autolink frame fixed and re-verified (probe violations 10 -> 0); S4 wording fixed; S3 reference links deferred to KU-win-006.
- Technical: verdict FAIL (1 High blocking, 2 Medium, 4 Low). Blocking autolink bug fixed; doc/sample/oracle issues fixed; ancestor-span model deferred to the decoration unit.
- Regression: pass-with-findings (S4 only). No regression; the block refactor improved incremental reparse from ~0.105 ms to ~0.051 ms (documented with provenance).
- Brainstorm: next units reference-definition table (KU-win-006) and decoration model v1; viewport layout + UTF-16 as the parallel lane.

## Notes
- Deferred gaps are documented: cross-block reference links and ancestor-preserving spans.
- `inline_parse_ms` is load-sensitive; the variance gate can fail under external machine load.

Verdict: ACCEPTED.
