# KU-win-017 finding triage (2026-12-09)

## Accepted (fix now)
- **F-AR-001 / F-TR-001 (S2)** After a failed save the host applies a stale optimistic clean `SetTitle` last, so the window shows "file - Kern" while `is_dirty()` is true, and the drift persists through further typing. Fix the effect ordering: only clear the title/dirty after a confirmed save; `SaveFailed` restores dirty and emits one error.
- **F-AR-003 (S2)** An empty buffer paints no caret and no line at all (startup untitled, whitespace-only files, after Ctrl+A + Backspace). Fix so an empty document always paints at least one caret line.
- **F-AR-004 (S2)** `Open` (and `WM_CLOSE`) silently destroy unsaved edits. Add a dirty guard: refuse or emit an explicit confirmation effect; never discard silently.
- **F-AR-007 / F-TR (S3)** `WM_CHAR` bypasses modifier policy: Ctrl+Space inserts, AltGr text is inserted although the report says dropped. Fix the policy and align the report.
- **F-TR-002 / F-AR-005 (Medium)** Every width-changing `WM_SIZE` does a synchronous full rewrap (57.6-68 ms/event; 458 ms cold open). Coalesce resizes (defer to `WM_EXITSIZEMOVE` or debounce) or make the rewrap incremental.
- **F-TR-003 / F-AR-006 (Medium)** `line_runs` rescans the whole display entry per visible line (~1 ms/frame for a 200k-char block) and allocates per line. Add a per-line run iterator or cache.
- **F-TR-004 (Medium)** `GdiMetrics::advance` is an uncached `GetTextExtentPoint32W` per char; use `tmAveCharWidth` for the monospace path or cache.
- **F-TR-005 (Medium, API)** The renderer seam lacks `TextRun.width`, `LinePaint.baseline`, and a metrics line-break hook. Add them.
- **F-AR-008 (S3)** GDI ignores strong/emphasis/strikethrough. Paint the styles (bold/italic fonts) if cheap, or document the M0 limitation in the report.
- **F-AR-010..014 / F-TR lows / F-RR-001 (S4)** Savepoint dirty flag, resize with height 0 dropping the width change, `SaveFailed` with no pending save, randomized-oracle independence, MSRV metadata, unchecked GDI failures, `&'static mut Host`, `WM_SYSKEYDOWN`, silent startup failures, `KeyAction::Save` layering, duplicated background color, and the test-coverage gaps (wrapped-line paint, Painter test double, byte-vs-char caret).

## Deferred
- Tab/widget advance verification, real GDI/DPI behavior, IME, DirectWrite/D2D, selection paint + mouse + clipboard, file dialogs - next units (only validatable on Windows for the rendering parts).
- Bidi - needs a bidi-aware display map.

## Rejected
- None.
