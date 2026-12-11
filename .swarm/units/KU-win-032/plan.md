# KU-win-032 plan

## Approach A (chosen)
- `kern-shell/src/outline.rs`: `OutlineItem { level: u8, text: String, source: usize }`; `outline_items(index) -> Vec<OutlineItem>` walking blocks whose leaf is `AtxHeading(level)`/`SetextHeading(level)` (or the public kind), taking the block's text with inline markers stripped via the decoration/display map (marker pieces are Hidden), and `source` = block byte start.
- Reuse `ListOverlay` with `ListItem { id: source.to_string(), label: "  ".repeat(level-1) + text, detail: None }`.
- Events: `OutlineRequested` (Ctrl+Shift+O), `Overlay*` shared events.
- Accept: `set_caret(source)` + `ScrollTo` (or the existing viewport command), then close.
- Paint reuses `OverlayPaint`; indentation is in the label.
- Modal target table extended.

## Approach B (rejected)
- A separate outline widget: the overlay already covers rows/filter/selection/paint.

## Risks
- Heading display text: stripping inline markers requires the decoration pieces for the heading block; use the display text from `DisplayMap` with Hidden pieces removed.
- Headings in containers: source offset is the block start (after markers), so jumping lands inside the container; acceptable and testable.
- Empty headings (e.g. `#` alone) should appear with placeholder text or be skipped - define.
- Order and duplicates.

## Rollback
Revert the commit; quick open remains.
