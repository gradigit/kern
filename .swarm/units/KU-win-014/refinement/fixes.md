# KU-win-014 finding triage (2026-12-09)

## Accepted (fix now)
- **F-TR-001 / F-AR-001 (S2)** Vertical motion ignores caret affinity at shared soft-wrap boundaries: Down from column 0 does not appear to move, Down from a wrap boundary skips a line, Home on a wrapped continuation jumps to the previous line's end, End jumps to the next line's start, Up becomes a no-op after `set_caret`/Home/horizontal moves. Fix with affinity-aware line lookup and explicit rules for vertical motion and Home/End; add the four measured cases as tests.
- **F-AR-002 (S3)** Home/End always return Before/After and paint on the neighbouring line on wrapped lines. Fixed by the same affinity work; test all four cases.
- **F-AR-003 (S3)** Widget deletion is not atomic: Backspace at a revealed image removes `)` and Delete removes `!`. Fix so backspace/delete remove the whole widget construct, and make the existing marker test use a multi-char construct.
- **F-AR-004 (S3)** The randomized replay has no per-command reference `String` model (AC-2), and the motion matrix chains motions and tolerates stuck motions. Add an independent reference model compared after every command, and independent per-motion assertions with stuck-motion detection.
- **F-AR-005 / F-TR (S3)** `Command::SetWidth` does not follow the caret while `set_width` does (caret can end off-screen); `needs_repaint` is false after scroll/viewport changes. Fix both and test.
- **F-TR (S3)** Some edits rebuild the layout twice while the report claims once. Fix to a single rebuild.
- **F-TR (S3)** Missing command surface: add select-all, word delete, indent/outdent, and clipboard visible-text plus composition hooks (policy stubs are acceptable). Add a public history-seal API.
- **F-AR-006 / F-AR-007 (S4)** DocumentEnd vs `set_caret(before(end))` when the document ends with a hidden marker; Join/Enter ownership at a block-gap offset.
- **F-RR-001 (S4)** The report says "0 ignored"; correct it.

## Deferred (documented)
- **Grapheme atomicity (AC-2 partial)**: combining marks are still separate caret stops (inherited from the display map). A dedicated unicode/grapheme unit should fix it with a segmentation policy.
- Dirty-set contract refinement and incremental layout M1 - next unit.

## Rejected
- None.
