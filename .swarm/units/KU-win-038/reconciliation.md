# KU-win-038 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: clean/untitled reset, dirty prompt save/discard/cancel, save failure, palette + Ctrl+N, recents unchanged, seeded randomized | 1,191 tests, 0 failures; 12 new_document tests plus reset-table, IME, prompt-identity and scrollbar-ordering tests; independent seeded model checks Save path/contents | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-shell; the orchestrator's USAGE.md/docs-test edits are recorded as waived | WAIVED (orchestrator doc edits) |

## Review disposition
- Adversarial: pass-with-findings (no S1/S2; 1 S3, 4 S4). Stale docs, prompt identity, scrollbar ordering, IME test and the alias were fixed.
- Technical: pass with findings (1 S3, 7 S4). Stale docs, guard strength, scope record, alias, coverage, model independence and literal duplication fixed.
- Regression: pass-with-findings (1 S3 stale docs, fixed; S4s addressed).
- Brainstorm: consolidate the v1 contract now (triage table, session matrix); only two more small units; sheet mouse next.

## Notes
- `ConfirmChoice` serves both Close and New through one prompt slot with a document generation guard.
- A duplicate answer to an older prompt of the same generation is indistinguishable without a token in the event API; the modal host cannot produce two prompts.
- Win32 `VK_N`/confirm box remain type-checked only.

Verdict: ACCEPTED.
