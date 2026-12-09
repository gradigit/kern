# KU-win-019 plan

## Approach A (chosen)
- kern-view: `set_selection(anchor, head)`, `select_word(offset)`, `select_line(offset)`, `Command::DeleteSelection`, `selected_text()`, and `selection_lines(&LayoutView)` returning per-line source ranges.
- kern-shell `App`:
  - `Event::Mouse(MouseEvent { kind: Down|Up|Drag|DoubleClick|TripleClick|Wheel, x, y, modifiers })`;
  - selection anchor kept on shift-click; drag updates the head;
  - `Event::Clipboard(Option<String>)` for paste, `Effect::SetClipboard(String)`, `Effect::RequestClipboard`;
  - `Event::Focus(bool)`;
  - `Event::ScrollBar(ScrollBarEvent)` and `Effect::SetScrollInfo { position, max, page }`;
  - `PaintPlan` line entries gain `selection: Vec<SelectionSpan { x, width }>` and a `caret_visible` flag.
- win32 host: `WM_LBUTTONDOWN/UP`, `WM_MOUSEMOVE` with `SetCapture`, `WM_LBUTTONDBLCLK` (`CS_DBLCLKS`), `WM_MOUSEWHEEL`, `WM_SETFOCUS/WM_KILLFOCUS`, clipboard via `CF_UNICODETEXT`, `SetScrollInfo`/`WM_VSCROLL`.
- Hit testing from `kern-layout` (`offset_at_point`, `caret_rect`) supplies positions.

## Approach B (rejected)
- Painting selection by re-running layout per selection: the line boxes already carry display ranges; compute spans from them.

## Risks
- Selection spans across soft wraps and hidden markers; use display map + affinity.
- Mouse coordinates include scroll offset; convert carefully.
- Clipboard ownership/lifetime in Win32 (global memory must be freed after SetClipboardData).
- Scrollbar range updates on every edit (cheap, but avoid layout if unchanged).
- Double/triple click ranges must match the platform convention.

## Rollback
Revert the commit; keyboard-only editing remains.
