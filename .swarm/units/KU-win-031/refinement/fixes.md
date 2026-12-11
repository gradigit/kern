# KU-win-031 finding triage (2026-12-11)

## Accepted (fix now)
- **F-AR-001 (S2)** Reopening the overlay after a non-empty filter selects a stale row (filter to row 9, Escape, Ctrl+P -> row 9 selected; Enter opens the wrong file). Cause: `open_with` sets `selected = 0` but `refilter` reads the old `filtered` index before it is recomputed. Fix the ordering and add the repro test.
- **F-AR-002 (S3)** A coalesced sheet save flushed on close can overwrite recents persisted by a document open/save while the sheet was open (`SaveConfig` payloads `[["b.md"], []]`). Fix: build the saved config from the current shared state (or merge recents at save time), and add the interleaving test.
- **F-TR-001 / F-AR-005 (Low)** The query-row elision budget ignores the `"> "` marker GDI prepends (and the count), so a long query overlaps the right-aligned count. Fix the budget.
- **F-TR-002 / F-AR-003 (Low)** Recents dedupe is a lexical heuristic, not canonical paths. Document the deviation (or canonicalize), and add a clear-recents action / privacy note.
- **F-TR-003/004 (Low)** Untested read-only "never save recents" path and a capped-dedupe test that never reaches its duplicate. Fix both.
- **F-TR-005 (Low)** Sheet/overlay precedence is encoded in two hand-maintained lists; a future `Overlay*` event could bypass the sheet. Make it one source of truth.
- **F-TR-006/007 (Low)** `ListOverlay` lacks item replacement that preserves the query; `App::open(...).with_config(...)` silently drops the constructor's recent. Fix.
- **F-AR-004 (S4)** `move_page` overflows `i64` and panics in debug with saturated arguments. Use saturating math.
- **F-AR-006 (S4)** `OverlayQueryChanged` accepts control characters. Reject/strip them.
- **F-AR-007/008 (S4)** Unicode matching gaps beyond the documented `İ`; page movement wraps a full page over short lists. Fix or document.
- **F-TR-008/009 + F-RR-001/002/003 (S4)** Report wording, suite count, recents persistence privacy, settings-file write warning on the default path, blocking `exists()` checks on open.

## Deferred
- Mouse row selection, open-vs-reveal, matched-char highlighting, MRU tie-break, frecency, recent folders - next quick-open polish.
- Outline overlay, DWrite pure half, command palette, tabs, images, benchmark packet, Windows bring-up - later units.

## Rejected
- None.
