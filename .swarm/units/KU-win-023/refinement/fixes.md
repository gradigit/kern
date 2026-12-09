# KU-win-023 finding triage (2026-12-10)

## Accepted (fix now)
- **F-TR-001 / F-AR (Medium/S3)** Composition paints nothing on an empty document (`composition_paint` returns `None`; the fallback caret line hardcodes `composition: None`). Fix the fallback line so the first composition in a new file is visible.
- **F-TR-004 / F-AR (S2, low confidence)** `WM_CHAR` is guarded by "composition is live", not message origin: a `GCS_RESULTSTR` commit clears the composition before `WM_IME_ENDCOMPOSITION`, and `WM_IME_CHAR` has no arm, so a real IME can double-insert (or lose text). Fix: track the IME result origin, handle `WM_IME_CHAR`, and add a headless IME message state-machine test.
- **F-AR S3 composition issues** An empty IME result commits over a selection and deletes it (ignore/cancel empty results); an identity edit keeps the composition and the later commit overwrites the pasted text (any document edit cancels composition); a composition anchored inside a revealed widget survives a motion and the commit edits hidden source (validate/cancel on invalidation); focus loss leaves a composition live (cancel on focus loss).
- **F-TR-002/003 (Low)** The composition anchor always uses `Affinity::Before` (paints on the previous line at a soft wrap, x can exceed the line), and tab advances are measured from the composition start instead of the line pen. Fix both.
- **F-TR-005 (Low)** Find-focused `Cancel` returns before cancelling, and the cancel outcome is discarded so no repaint is requested (also F-RR-001). Fix.
- **F-TR-006 (Low)** Public `set_composition` accepts non-caret ranges that can split CRLF/widgets. Validate and reject.
- **F-TR-007/008/009 (Low)** The DPI clamp acceptance criterion is unobservable and untested; a stale "policy stub" comment; no OKF wiki entry/no-impact note.
- **F-AR S4s** `App::dpi` starts at 96 (init from the host), identical `set_metrics` re-measures (no-op fast path), `SyncStats::is_empty` ignores metrics flags, the seeded test's edit oracle replays `last_edits` (make it independent), and `set_metrics` silently re-normalizes the selection anchor (flag it).
- **F-RR-002 (S4)** The event-soup test treats composition events as always having run a command; fix the bookkeeping.

## Deferred
- Per-clause underline (`GCS_COMPATTR`), in-composition caret (`GCS_CURSORPOS`), candidate window, `WM_IME_SETCONTEXT`/`WM_IME_REQUEST`, TSF, CJK composition in find fields (needs the child `EDIT`), multi-monitor DPI (`WM_GETMINMAXINFO`), renderer R1/R2, packaging, benchmark harness, Windows bring-up - later units.

## Rejected
- None.
