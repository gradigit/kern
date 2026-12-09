# KU-win-022 finding triage (2026-12-10)

## Accepted (fix now)
- **F-AR-001 / F-TR-001 (S2/Medium)** Replace-one replaces the normalized selection, not the active match. Repro: `"i ![image](pic.png) tail"`, query `i`, replacement `XX`, Alt+R twice -> `"XX ![XX tail"` (rest of the image deleted) instead of `"XX ![XXmage](pic.png) tail"`. Same class for CRLF. 90/200 seeded Markdown rounds diverge from the "replace the active range" model. Fix: replace exactly the active match range, normalized to safe boundaries, and add the widget/CRLF repros.
- **F-AR-002 (S3)** Undo of replace-all does not always restore the exact selection (7/200 rounds drift, e.g. `3..13` -> `3..15`). Fix: store and restore the pre-edit selection in the history entry.
- **F-AR-003 / F-TR-005 (S3/Low)** Identity replace-all (`one` -> `one`) reports "Replaced 2 matches", records no undo step, and collapses the selection irrecoverably. Either record a real edit or report accurately and keep the selection.
- **F-TR-002 (Low)** Alt+R/Alt+A guards check only `alt`, so AltGr (`Ctrl+Alt`) runs replace instead of typing. Use `alt && !ctrl`.
- **F-TR-004 (Low)** Redo after replace-all restores the document-end caret instead of the parked first-match caret. Fix the redo selection.
- **F-TR-003 (Low)** `Command::ReplaceAll` hardcodes the cap and discards `truncated`; channel it back or document the shell-only enforcement.
- **F-AR-004 (S4)** Replace-one wraps into its own output at the last match, so repeated Alt+R inflates the document (`a` -> `aa` -> `aaa`). Advance past the inserted text even when wrapping.
- **F-AR-005 (S4)** `replace_one` validates only range bounds; a mismatched caller text silently replaces unrelated text. Validate that the active range matches the text or document the precondition.
- **F-TR-006/007 (Low)** Add the app-level randomized replace-one test and widget/AltGr cases; correct the report overstatements.

## Deferred
- Regex + templates, streaming/uncapped replace, hidden-source policy, case-preserving replace, background worker, child EDIT strip - next find unit.
- IME, DPI, DirectWrite/D2D renderer, packaging, benchmark harness, Windows bring-up - later units.

## Rejected
- None.
