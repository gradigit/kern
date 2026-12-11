# KU-win-031 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: overlay filter/selection, quick-open filtering, recents, accept/cancel, paint, seeded randomized | 986 tests, 0 failures; 18 quick-open tests + 10 overlay + 4 config; filter pinned by an independent oracle | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-shell, .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (1 S2, 1 S3, 6 S4). Reopen-selection and recents-clobbering fixed with repro tests; elision, canonicalization/privacy, overflow, control chars, unicode and page-wrap fixed or documented.
- Technical: accept (9 Low). Elision budget, canonicalization note, missing tests, precedence unification, item replacement, with_config recents and privacy fixed.
- Regression: pass-with-findings (3 S4). No golden changed; config backward compatibility independently verified.
- Brainstorm: next units outline overlay, then the DirectWrite pure half; bring-up packet if a Windows host appears.

## Notes
- Recents are persisted full paths with a clear command; canonicalization is lexical and documented.
- GDI overlay drawing remains type-checked only.
- Deferred quick-open polish: mouse rows, open-vs-reveal, matched-char highlighting, MRU tie-break, frecency, recent folders.

Verdict: ACCEPTED (headless + Windows-target type check; runtime pending a Windows host).
