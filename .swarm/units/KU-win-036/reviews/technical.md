# KU-win-036 technical review: overlay mouse interaction

Reviewer role: technical reviewer (read-only) · Date: 2026-12-12
Repository: `~/Projects/kern` (KU-win-036 changes uncommitted on top of `c928751`,
the KU-win-035 commit)

Reviewed: `windows/crates/kern-shell/src/{paint,overlay,app,gdi,win32}.rs`,
`windows/crates/kern-shell/tests/overlay_mouse.rs`, the unit's brief/plan/build report, and the
KU-win-033 technical review for expected depth. Severity is the impact if the finding is real
(Critical/High/Medium/Low); confidence is how sure I am it is real (High/Medium/Low).

**Summary: the policy is right, with one real wrong-target bug.** Click-select, second-click /
double-click accept, click-away cancel, inert header/footer/empty slot and the clamped wheel are
one shared implementation over the real paint geometry, and the press tracking is well thought
out. F-TR-001 is the exception: because the first click of a double click recenters the row
window, the double click re-runs the hit test against the moved window and can accept a
different row than the one the user clicked (reproduced: double-clicking the 6th visible row
opened the 8th item). Six Low findings: GDI rounds the painted band while the hit test does not
(F-TR-002), the derived second/third click of a gesture that closes the overlay still reaches
the editor (F-TR-003), GDI still re-derives the text margin and header formula (F-TR-004), a
stale two-page doc line (F-TR-005), a wheel remainder that survives a clamped step (F-TR-006),
and the report omits the GNU-target clippy AC-4 requires (F-TR-007). Every gate I re-ran
passes.

## Verification I ran (not taken from the report)

All in `windows/` unless noted:

| Check | Result |
|---|---|
| `cargo build --release` | exit 0 |
| `cargo check --workspace --target x86_64-pc-windows-gnu` | exit 0 (only the pre-existing `windres` warning) |
| `cargo clippy --workspace --all-targets -- -D warnings` | clean |
| `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` | clean (not in the report: F-TR-007) |
| `cargo fmt --all -- --check` | exit 0 |
| `cargo test -p kern-shell --test overlay_mouse` | 15 passed |
| `cargo test -p kern-shell --lib` | 117 passed |
| `cargo test --workspace --no-fail-fast` | my own full run: **1144 passed, 0 failed, 3 ignored** |

I also built a read-only probe under `.swarm/scratch/KU-win-036/probe/` (a path-dependency
crate with its own target dir; no repository file touched) that drives the real `App` with
`MockMetrics`; its output is quoted in F-TR-001 and F-TR-003.

## Findings

### F-TR-001 - A double click after the first click recentered the window accepts a different row

- **Severity**: Medium · **Confidence**: High
- **Evidence**: `app.rs:3702` computes `start = window_start(selected, filtered, visible_rows)`
  on every paint, and `app.rs:4447-4452` centers the selection (`selected - window/2`, clamped).
  The `DoubleClick` arm (`app.rs:3592-3601`) re-runs `paint.row_at(...)` against that paint and
  then does `select(position); overlay_accept()`. Probe (20 recents, 400x240, 6 visible rows):
  `rows=6 window_start=0 selected=Some(0)`; `Down` on the 6th row (offset 5) → `Repaint`,
  `selected=Some(5)`; after that click `window_start=2` and the row under the same screen point
  is filtered position 7; the following `DoubleClick` emits
  `OpenPath(.../item-07.md)` while the clicked row was `item-05.md`.
  `tests/overlay_mouse.rs:174-189` double-clicks in a 4-row list (shorter than the window), and
  the seeded driver (`tests/overlay_mouse.rs:576-583`, `609-611`) only asserts the overlay
  closed, so neither can catch this.
- **Expected**: the second click of a double click acts on the row the gesture started on (or at
  least the row the user clicked), not on whatever moved under the pointer.
- **Actual**: opening the wrong file in quick open, or running the wrong command in the palette
  (`Quit`, `Clear recent files`, ...) - the filtered order did not change, only the window did.
- **Fix**: keep the press across the non-accepting `Up` (it is taken today) and let `DoubleClick`
  prefer `press.position` when it is still in range (the filtered order is unchanged by a window
  shift), or change the window policy so a mouse selection never scrolls when the row is
  already visible (minimal scroll instead of centering). Add a test with more rows than the
  window that double-clicks a lower-half row and asserts the accepted id/path, not just closure.

### F-TR-002 - The hit band and the painted band are not the same numbers at sub-pixel boundaries

- **Severity**: Low · **Confidence**: High
- **Evidence**: `gdi.rs:819-824` rounds the selection fill
  (`panel.left + OVERLAY_ROW_INSET`, `row.y.round()`, `panel.right - OVERLAY_ROW_INSET`,
  `(row.y + row.height).round()`), while `paint.rs:321-328` and `paint.rs:352-363` compare the
  unrounded `f32` band. `paint.rs:263-266` and `build/report.md:25-26` claim the hit test "can
  never disagree with what GDI draws". Example (`panel.x = 100.4`, `row.y = 100.4`,
  `height = 20`): GDI paints x `104..295`, y `100..119`; `row_at` accepts x `≥ 104.4`
  (i.e. `105..295`) and y `100.4..120.4` (i.e. `101..120`) - pixel column 104 and row 100 are
  painted but not clickable, row 120 is clickable but not painted.
- **Expected**: one geometry for painting and hit testing, as the report states.
- **Actual**: two roundings. With today's integer client sizes and integer line heights the
  fractional parts are only `.0`/`.5` (where `round == ceil`), so the mismatch is latent and at
  most 1 px; a fractional line height (the DirectWrite path added in KU-win-035) or a fractional
  `Resize` would make it observable. GDI cannot run headless, so this is code reading only.
- **Fix**: round once in the shared band (e.g. have `OverlayRowPaint::rect` return integral
  coordinates - its existing test values are integral - so GDI can cast and the hit test compares
  the same numbers), or state the ±1 px tolerance in the docs and the report instead of "never".

### F-TR-003 - The derived second/third click of a gesture that closes the overlay reaches the editor

- **Severity**: Low · **Confidence**: High
- **Evidence**: `app.rs:1550-1560` swallows one `DoubleClick`, armed only by the release-accept
  at `app.rs:3589`. A `DoubleClick` accept (`app.rs:3592-3601`) and a click-away cancel do not
  arm it. `win32.rs:426-454` turns the third `WM_LBUTTONDBLCLK` into `TripleClick`, and
  `app.rs:2272-2285` makes the editor select a word on `DoubleClick` and a line on `TripleClick`.
  Probe: quick open open, `Down` outside the panel cancels it, then `DoubleClick` at the same
  point changes the editor selection `0..0 → 0..5`.
- **Expected**: a gesture that dismisses or accepts the overlay leaves the document selection
  alone (the click-away test asserts the caret for the `Down`, `tests/overlay_mouse.rs:215-226`).
- **Actual**: a double click away cancels and selects a word behind; a triple click on a row
  accepts it and then selects a line. The report notes the triple-click swallow gap
  (`report.md:174-176`) but not that the third message edits the selection.
- **Fix**: arm a swallow that survives the intervening `Up` and is cleared only by the next
  `Down` (covers release-accept, `DoubleClick` accept and click-away), or track the gesture. Add
  tests for double-click-away and triple-click-on-row asserting the document selection is
  untouched.

### F-TR-004 - GDI still re-derives the overlay text geometry

- **Severity**: Low · **Confidence**: High
- **Evidence**: `app.rs:753` (`OVERLAY_TEXT_MARGIN = 8.0`) is used at `app.rs:3685` for the
  elision budget, but `gdi.rs:812-813` hardcode `panel.left + 8` / `panel.right - 8`. Likewise
  `app.rs:3639-3640` and `app.rs:3724-3726` derive the row y from `OVERLAY_PADDING + header_height`,
  while `gdi.rs:838` draws the empty message at `query_y + line_height.ceil() + 2`. The sheet has
  the same pattern (`SHEET_TEXT_MARGIN` vs `gdi.rs:876-877`) - all pre-existing.
- **Expected**: this unit's own principle - the paint plan owns the geometry and GDI shares the
  constants - applied to the remaining constants, not only `OVERLAY_ROW_INSET`.
- **Actual**: the inset is now shared, but its two siblings are still duplicated: changing one
  silently desynchronizes the elision budget from the drawn position.
- **Fix**: move `OVERLAY_TEXT_MARGIN` (and the header formula) into `paint.rs` next to
  `OVERLAY_ROW_INSET`, or put the text x/budget into `OverlayPaint`.

### F-TR-005 - paint.rs still describes a two-page overlay

- **Severity**: Low · **Confidence**: High
- **Evidence**: `paint.rs:256-257` says "The generic list overlay (quick open, the outline)";
  the palette is the third page everywhere else (`paint.rs:426-428`, `app.rs:54`,
  `overlay.rs:4-7`).
- **Expected**: prose matching the three-page picker.
- **Actual**: the file this unit edited keeps the two-page wording the KU-win-033 review already
  flagged (its F-TR-006).
- **Fix**: "(quick open, the outline or the command palette)".

### F-TR-006 - The wheel remainder survives a clamped step and delays a reversal

- **Severity**: Low · **Confidence**: Medium
- **Evidence**: `app.rs:3617-3631` updates `wheel_rows` before `move_clamped` and keeps it when
  the move is clamped away. Walkthrough at the last row (line height 20): `Wheel(+18)` twice
  leaves `wheel_rows = 0.8` and no movement; the next `Wheel(-20)` does nothing
  (`wheel_rows = -0.2`), so the user must scroll up about 1.2 rows before the selection moves.
- **Expected**: at a clamped end, sub-row motion that could not be applied is dropped, so
  reversing direction responds immediately.
- **Actual**: the stale positive remainder cancels part of the reversed scroll.
- **Fix**: when `move_clamped(whole)` returns false and `whole != 0`, reset `wheel_rows` to 0
  (the selection cannot move further in that direction). Add a test: at the end, wheel down
  fractionally twice, then one full row up, and assert the selection moved.

### F-TR-007 - The report's gate list omits the GNU-target clippy AC-4 requires

- **Severity**: Low · **Confidence**: High
- **Evidence**: `brief.md:27` (AC-4: "clippy `-D warnings` (host and GNU target)"); the gate
  section `report.md:117-157` lists build, test, host clippy, GNU `check` and fmt - no GNU
  clippy - while the report says "All five gates pass".
- **Expected**: both clippy invocations, or the acceptance criterion narrowed.
- **Actual**: one is unreported. I ran it: clean. So this is a report gap, not a code gap.
- **Fix**: add the command and its result to the report.

## Strengths

- **The hit test is the paint geometry.** `OverlayPaint::row_at` walks the same `OverlayRowPaint`
  the painter consumes and returns a filtered position, so the app needs no second translation
  (`select`/`move_by` take positions). `window_start` is carried in the plan, `offset_of` is its
  inverse, and the panel/row edges use the Win32 RECT convention consistently.
- **One policy, three pages, and the right layer.** The mouse runs in the `Picker` arm of
  `modal_target`, so quick open, the outline, the palette and filtered lists share it, the sheet
  above it swallows mouse and wheel, and the find strip/editor only see clicks with no picker
  open. The routing table is not duplicated in the host.
- **Press tracking is careful.** `was_selected` is read before selecting, the release re-checks
  the hit row and the current selection, a press that selects never accepts on its release, a
  drag between press and release never accepts, and `press`/`wheel_rows` are reset when a page
  opens.
- **The derived double-click is handled.** The one-shot swallow after a release-accept is the
  right shape for the `Down, Up, DblClk` sequence (F-TR-003 is the remaining gesture gaps).
- **The wheel is total.** Clamped (never wraps), fractional remainder, `trunc` toward zero,
  saturation through `i32`, non-finite delta and non-positive line height ignored, and the
  selection-driven window keeps the selection visible by construction.
- **Tests are independent and broad for the size.** Per-test scratch dirs (pid + counter, inside
  the repo), fresh apps, all three pages, a filtered list, header/footer/empty slot, drag,
  swallow, wheel clamp and fraction, sheet-over-picker, editor fallback, and a deterministic
  seeded driver (`SplitMix64(0x5EED_0036)`, 8 × 90) that asserts Down-on-row selection,
  double-click closure, wheel monotonicity, paint-window round trips and that the document is
  never edited while the overlay is open.
- **Honest report.** The headless/Windows-only split (GDI rounding, real message loop and DPI are
  type-checked only), the selection-driven window, the empty slot and the triple-click gap are
  disclosed rather than papered over. The host change really is comments only: the wndproc
  already forwarded left-button, double-click (`CS_DBLCLKS`), wheel and captured drag.

## Open questions (not findings against this unit)

1. **Wheel semantics.** The wheel moves the selection rather than an independent scroll offset,
   so it changes what Enter will do. The AC ("scrolls the row window ... keeping the selection
   visible") is satisfied only in that reading; a VS Code-style picker scrolls without moving
   the selection. The report's limitation is honest; if it changes, `ListOverlay` should own a
   window start and `window_start` should move there.
2. **Centering.** Even a single click on a lower-half row jumps the list. Minimal scroll would be
   less jarring and would remove F-TR-001 as a side effect; centering is pre-existing, but the
   mouse made its consequence concrete.
3. **Hover.** No hover highlight: the host dispatches `WM_MOUSEMOVE` only while captured, so a
   hover affordance needs a host change. Correctly out of scope.
4. **Click-away passthrough.** A click outside cancels even over the find strip/status and is not
   passed through; that is the documented policy, and the single click does not move the caret.
   Only the derived double click leaks (F-TR-003).
5. **DPI.** Everything (paint, metrics, mouse) is in physical client pixels, so the hit test is
   DPI-consistent by construction; the real coordinates remain unobserved until a bring-up
   session.

## Verdict

**Accept with one required fix.** The design is right: the hit test is the paint plan, the
policy lives once in the modal router, and the press tracking and wheel handling are careful.
F-TR-001 is a real wrong-target bug (it can open the wrong file or run the wrong command) and
should be fixed before acceptance, with a test that asserts the accepted row. F-TR-002 through
F-TR-007 are Low: one latent geometry rounding, two gesture leaks, two pre-existing geometry/doc
duplications and one report omission. I independently reproduced the release build, host and GNU
clippy, the GNU check, fmt, the focused overlay suites (15 + 117) and the full workspace suite
(1144 passed, 0 failed, 3 ignored).
