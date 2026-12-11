# KU-win-031 plan

## Approach A (chosen)
- `kern-shell/src/overlay.rs`: `ListItem { id: String, label: String, detail: Option<String> }`, `ListOverlay { items, query, filtered: Vec<usize>, selected, open }` with `set_query`, `move_by`, `accept`, `cancel`, and a documented filter (`subsequence` match, case-insensitive, ranked by match start then label length then label).
- `QuickOpen` uses the overlay with recents from `Config.recent_files: Vec<String>`.
- Events: `QuickOpenRequested`, `OverlayQueryChanged(String)`, `OverlayMove(i32)`, `OverlayAccept`, `OverlayCancel`.
- Effects: `OpenPath(PathBuf)`, `SetOverlay(Option<OverlayPaint>)`.
- Recents: `remember_recent(path)` on successful open and save, dedupe by canonical-ish path string, most-recent-first, cap 20.
- Paint: `PaintPlan.overlay: Option<OverlayPaint { rect, rows: Vec<OverlayRow { label, detail, selected }>, footer, empty_message }>` drawn by GDI.
- Keymap: Ctrl+P opens; while open, chars filter, Up/Down, Enter, Escape.

## Approach B (rejected)
- A one-off quick-open struct: the overlay will be reused for headings/commands.

## Risks
- Path normalization (Windows separators, case-insensitive paths) - dedupe policy documented.
- Modal interaction with find strip/settings sheet (stacking order).
- Filter performance on a small recents list is trivial; keep it simple.
- Paint geometry with long paths (elide).

## Rollback
Revert the commit; recents config field stays backward-compatible via serde default.
