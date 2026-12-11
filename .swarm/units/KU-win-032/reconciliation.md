# KU-win-032 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: extraction, filtering, accept jump, paint, stacking, seeded randomized | 1,025 tests, 0 failures; 10 extraction + 14 integration outline tests; container/upward/multibyte/CRLF/setext cases added | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-shell, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (S3/S4). Jump target, NBSP preservation, narrow elision, duplicate ordering and test gaps fixed; tab-indented heading deferred to kern-core.
- Technical: accept (7 Low). Marker-start jump fixed with container tests; pid-dependent test fixed and run 10x; helpers/accept/modal check deduplicated and typed; test gaps filled.
- Regression: pass-with-findings (3 S4). Quick-open behavior preserved hunk-by-hunk; goldens byte-identical.
- Brainstorm: next units command palette, then the bring-up readiness packet; DWrite pure half when shaping is the priority.

## Notes
- Tab-indented heading remains a kern-core block-model gap (characterization test pins it).
- GDI/Win32 behavior remains type-checked only.
- The kern-bench timing flake is pre-existing and untouched.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
