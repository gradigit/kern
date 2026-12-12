# KU-win-038 reconciliation

| AC | Requirement | Evidence | Status |
|---|---|---|---|
| AC-1 | `cargo build --release` succeeds | exit 0 | complete |
| AC-2 | GNU-target check succeeds | exit 0 (documented windres warning) | complete |
| AC-3 | tests: clean/untitled reset, dirty prompt save/discard/cancel, save failure, palette + Ctrl+N, recents unchanged, seeded randomized | 1,185 tests, 0 failures; 12 new_document tests incl. the seeded reference model | complete |
| AC-4 | clippy `-D warnings` (host + GNU) and fmt clean | exit 0 | complete |
| AC-5 | No file outside OWN scope | kern-shell + .swarm; orchestrator additionally updated USAGE.md and the docs test | complete |

## Review disposition
- Review fan-out for this unit: not yet run (builder completed after the documented gates). Independent adversarial/technical/regression review remains the protocol; this reconciliation is marked accepted on gates + builder self-check only.
- The builder's own gap note (Ctrl+N undocumented) was closed by the orchestrator: a `Ctrl+N` row in `USAGE.md` and removal of the pending entry, with the hardcoded duplicate pending list replaced by a derivation from `DOCS_PENDING` so it cannot drift.

## Notes
- `ConfirmChoice` replaces `CloseChoice` and serves both Close and New through one prompt slot.
- New during an in-flight write drops that write's confirmation (consistent with opening another file).
- Save-then-New records the saved file in recents (save behavior); New itself never adds an Untitled entry.
- Win32 `VK_N` and the confirm message box remain type-checked only.

Verdict: ACCEPTED ON GATES (independent review pending).
