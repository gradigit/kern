# KU-win-020 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 | complete |
| AC-3 | tests: detection, byte-identical round trips, line endings, surrogates, empty/no-newline/CRLF-only, 3.8 MB fixture in UTF-16/CRLF, malformed fallback, shell path | 578 tests, 0 failures (1 ignored golden regen); kern-shell 108; encoding 30 tests | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-shell + .swarm | complete |

## Review disposition
- Adversarial: pass-with-findings (2 S3, 4 S4). Clean-save passthrough fixed the silent rewrite class; meta refresh, CR insertion, mixed-ending/binary and BOM ambiguity addressed or documented.
- Technical: accept with minor revisions (1 Medium, 5 Low). The false round-trip claim was corrected and the behavior fixed; tie-break, effective encoding, repair flag, CR text, and coverage gaps fixed.
- Regression: pass-with-findings. Previous shell suites intact; save-shape changes consistently applied; no test weakened.
- Brainstorm: next units Windows bring-up + smoke, encoding follow-ups, find bar.

## Notes
- Edited BOM-less UTF-16 is still rewritten (unsupported encoding, documented).
- Binary/NUL and UTF-32-BOM guards are deferred and documented; clean saves are byte-preserving.
- The repair warning is a modal box at save time.
- The Win32 host half remains type-checked only.

Verdict: ACCEPTED.
