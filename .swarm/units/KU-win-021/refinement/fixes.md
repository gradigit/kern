# KU-win-021 finding triage (2026-12-10)

## Accepted (fix now)
- **F-TR-001 / F-AR-001 (Medium/S3)** Case-insensitive search folds the whole document and builds a 24-byte-per-byte origins vector on every query change: ~91 MB and ~0.1-0.2 s per keystroke on the 3.8 MB fixture (vs ~2 ms case-sensitive), 256 MB peak on 10 MiB. Fix the cheap mitigations now: empty-query early-out (before materializing the document), ASCII fast path, sparse origins (only when folding changes length), cached haystack across keystrokes. Measure and record memory/time before/after. A background worker is deferred.
- **F-TR-002 (Low)** `hit_spans` costs 19.5 ms/frame on dense prose (two caret-geometry calls per covered line). Optimize with per-line precomputation or binary search; add a perf note.
- **F-AR-002 (S4)** Escape restores pre-find byte offsets after edits, so it can select different text. Clamp/validate the restored selection against the current document.
- **F-TR-003..007 (Low)** Add an active-index setter / search-from-offset (needed for replace-next), a cap-truncation signal, the untested app-level "edit while find open" refresh test, perf/memory docs, and a hidden-only match policy (counted but not painted).
- **F-AR S4s** Ctrl+Backspace deletes one query char; query-change navigation restarts at 0 (document or fix); silent 10k cap (signal); `ẞ` fold documented; active hit painted under the selection (paint order); make the randomized oracle independent of `fold`.

## Deferred
- Replace (one/all), regex toggle, background search worker, child EDIT strip, mouse-editable strip, match map at the client edge - next find unit.
- IME, DPI, DirectWrite/D2D renderer, packaging, Windows benchmark harness, Windows bring-up - later units.

## Rejected
- None.
