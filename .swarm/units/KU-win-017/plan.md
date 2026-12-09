# KU-win-017 plan

## Approach A (chosen): thick headless app, thin Win32 host
- `kern-shell/src/lib.rs`: `App { state: EditorState, viewport_height, width, path }` with `handle(Event) -> Vec<Effect>` and `paint_plan() -> PaintPlan`.
- `Event { Key(KeyEvent), Text(String), Resize, Scroll, Save, Open(PathBuf) }`; `Effect { Repaint, Save(PathBuf), SetTitle(String), Quit }`.
- `PaintPlan { width, height, background, lines: Vec<LinePaint { y, runs: Vec<TextRun { x, text, style }>, caret: Option<Rect> }> }`.
- `kern-view/src/input.rs`: pure `keymap(KeyEvent) -> Option<Command>`.
- `cfg(windows)` modules: `win32.rs` (RegisterClass, CreateWindow, message loop, WM_PAINT with double buffer, WM_KEYDOWN/WM_CHAR/WM_SIZE/WM_MOUSEWHEEL, WM_DESTROY), `gdi.rs` (GdiMetrics: monospace HFONT, GetTextExtentPoint32; GdiPainter: TextOutW, FillRect, caret).
- `main.rs` (cfg windows) opens a file path from argv, runs the loop; a headless `main` for Linux prints that the GUI requires Windows.

## Approach B (rejected)
- Full WinUI/DirectWrite first: too much unverifiable surface before a first window exists.

## Risks
- `windows-sys` API surface and types must compile for windows-gnu; keep the host small.
- Keyboard mapping: WM_KEYDOWN for control keys, WM_CHAR for text; avoid double insertion.
- Layout coordinates are f32: convert to integer pixels at the painter boundary.
- Scroll/anchoring: use the view's scroll command.
- Can't run: document exactly what a Windows user must run to validate.

## Rollback
New crate; remove from workspace with user approval.
