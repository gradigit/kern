# KU-win-038 finding triage (2026-12-12)

## Accepted (fix now)
- **Stale docs (F-TR-001 / F-AR-001 / F-RR-001, S3)** `USAGE.md:23` documents Ctrl+N while `USAGE.md:154` and `BRING-UP.md:326` still say there is no new-document command. Fix both and add a New entry to the docs guard.
- **F-TR-002** AC-5 is marked complete although `USAGE.md` (outside the brief scope) changed, and the report claims no out-of-scope change. Correct the report/reconciliation record.
- **F-TR-003** The rewritten docs row test derives both sides from `shell_shortcut`, so a binding removed from code still passes. Restore a discriminating assertion (literal expected set or the old count check).
- **F-TR-004 / F-AR-005** `Ctrl+Shift+N` silently aliases New, undocumented. Either document it or remove the alias.
- **F-TR-005 / F-AR-004** Reset-table rows for encoding/line endings, dropped pending save, "sheet unchanged" and IME semantics have no tests. Add them.
- **F-TR-006** The seeded reference model reuses the app's `ConfirmChoice` and never checks the `Save` effect's path/contents; there are no Open events. Make it independent and cover those.
- **F-TR-007** The close-prompt message literal is duplicated in `win32.rs`. Deduplicate.
- **F-TR-008** The `PRIMARY` shortcut list omits Ctrl+N. Add it.
- **F-AR-002 (S4)** No prompt identity: a stale second `NewConfirmed` answer applies to the current document and can erase typing in the fresh document. Add a prompt token/generation so stale answers are ignored.
- **F-AR-003 (S4)** `SetScrollInfo` is appended after re-entrant effects, so a nested New reset can be overwritten by pre-reset scrollbar metrics. Fix the effect ordering.

## Deferred
- Settings-sheet mouse, find-field editing, hover, right-click, COM adapter, images/math/mermaid, accessibility, installer/signing - later units or declared limitations.
- Session kit (panic probe + no-UI mode + evidence script) and the v1 triage table - next infra unit.

## Rejected
- None.
