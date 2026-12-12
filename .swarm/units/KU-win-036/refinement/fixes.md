# KU-win-036 finding triage (2026-12-12)

## Accepted (fix now)
- **F-TR-001 (Medium, reproduced)** In a list longer than the window, the first click of a double-click recenters the row window, and the double-click re-runs the hit test against the moved window: double-clicking the 6th visible row opened item 7, not item 5. Fix: capture the row at press time and use it for the accept; add a test that asserts the opened item (not just that the overlay closed).
- **F-AR S3 (triple-click after accept)** The third click of a triple-click after an accept reaches the editor and selects a line. Fix: swallow the derived click sequence after an accept/click-away (gesture suppression counter), not just the next press.
- **F-AR/F-TR S4s** A mouse press survives a settings-sheet round trip, a drag away/back and a wheel round trip, so a release can still accept (the report says a drag never accepts). Reset the press state on modal changes, on leaving the row, and on wheel. Double-click-away cancels then selects a word in the editor - swallow the second click. A click over the find strip splits between layers (press cancels, release focuses find) - define ownership so a consumed press consumes its release.
- **F-TR (Low)** GDI rounds the painted band while the hit test uses floats ("can never disagree" is overstated) - share rounded geometry. GDI hardcodes the overlay text margin/header formula - share constants. A stale two-page doc line in `paint.rs`. The wheel remainder survives a clamped step - reset at the clamp. The report omits the GNU-target clippy required by AC-4 and has a suite-count nit.
- **F-AR (S4) randomized oracle** The wheel oracle checks direction only and doesn't model press state - strengthen it.

## Deferred
- Hover highlight (host pointer plumbing), drag selection in overlays (declared non-goal), New document, settings-sheet mouse, find-strip mouse editing, custom palette editor, COM adapter, bring-up - later units.

## Rejected
- None.
