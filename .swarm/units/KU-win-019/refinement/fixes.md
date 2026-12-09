# KU-win-019 finding triage (2026-12-09)

## Accepted (fix now)
- **F-TR-001 (High)** `select_line`/triple-click is wrong for every block after the first: `line_edge` mixes block-relative `DisplayLine::content_display` with the absolute `BlockMap::display_to_source_with` (`select_line(4)` on `"x\n\nabc"` yields `3..5` instead of `3..6`). Fix the coordinate model and add a multi-block regression test.
- **F-AR-005 (S2)** Selection ends can be left inside a widget after the caret reveal moves: `set_selection` normalizes against the old layout then settles at the head. Repro: `x ![image](pic.png) y`, Right x3, Shift+Right x18, Backspace -> `x !`, while copy claims the whole widget. Fix normalization against the settled caret/layout and add the repro as a test.
- **F-AR-010 (S3, host)** Win32 clipboard read scans for NUL unbounded by `GlobalSize`. Bound it.
- **F-AR-006/007/008/009/011/012 (S4)** Selection-only line-break span painted past the line; copy on a fully hidden selection wipes the clipboard (make it a no-op); `word_range_at` out-of-document for non-boundary offsets; double-click on an image selects `)`; clipboard allocation failure; stale drag anchor after open.
- **F-TR Lows** Wrap-boundary click affinity; latent `LineSelection.x` double offset; reveal/direction-dependent copy payload; Win32 clipboard robustness; scrollbar edge cases; single-char paste undo grouping; widget word selection; test coverage gaps; report accuracy slips.

## Deferred
- Find bar, IME, DPI, DirectWrite/D2D renderer, file fidelity M2, packaging, Windows benchmark harness - next units.
- Multi-cursor - needs a `Selections` refactor.

## Rejected
- None.
