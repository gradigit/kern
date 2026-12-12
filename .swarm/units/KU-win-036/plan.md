# KU-win-036 plan

## Approach A (chosen)
- `OverlayPaint` gains `rows: Vec<OverlayRowPaint>` with `rect` (already has rows? extend with rects) and `panel: Rect`; add `OverlayPaint::row_at(x, y) -> Option<usize>` and `is_inside_panel(x, y)`.
- `App::handle_mouse` while a picker is open: `Down` selects `row_at`; a second click on the selected row (or `DoubleClick`) accepts; outside the panel cancels; `Wheel(delta)` moves the row window by `delta` rows with clamping and keeps the selection visible.
- The Win32 host forwards `WM_LBUTTONDOWN`/`WM_LBUTTONDBLCLK`/`WM_MOUSEWHEEL` to the app while a picker is open (it already sends mouse events for the editor).
- Reuse for all three `PickerKind` pages through the shared picker state.
- Tests per the brief.

## Approach B (rejected)
- Per-page mouse handling: duplicated policy.

## Risks
- Row geometry must match GDI drawing exactly (row height, padding, scroll offset) - share the constants.
- Coordinates: client-area pixels vs logical units under DPI; the overlay paint is in client pixels today - document.
- Wheel delta units (WHEEL_DELTA multiples) and sign.
- Selection visibility when filtering shrinks the list.
- Modal stacking with the sheet and find strip: only the topmost overlay gets mouse events.

## Rollback
Revert the commit; keyboard interaction remains.
