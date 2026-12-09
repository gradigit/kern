# KU-win-023 plan

## Approach A (chosen)
- kern-view:
  - `Composition { text: String, range: Range<usize> }` state on `EditorState` (or App), with `set_composition`, `update_composition`, `commit_composition`, `cancel_composition`.
  - `EditOutcome` gains `composition_changed: bool` (or a `repaint_reason` set).
  - Painting: a `PieceKind`/style for composition text with underline, inserted into the decoration/paint plan without touching the document.
- kern-layout:
  - `LayoutEngine::set_metrics(&mut self, metrics)` (or metrics as a parameter) forcing a full re-layout; `Layout::build` already takes metrics.
- kern-view:
  - `EditorState::set_metrics` forwards to the engine, keeps the caret source offset, clamps, and updates the viewport.
- kern-shell:
  - `Event::Composition(CompositionEvent)` mapped from `WM_IME_*`/`WM_IME_COMPOSITION` in the host, `Event::DpiChanged(u32)` from `WM_DPICHANGED`, effects for repaint.
- Tests per the brief.

## Approach B (rejected)
- Painting composition as a document edit and undoing it: corrupts history and autosave.

## Risks
- Composition ranges shift when the document is edited during composition (usually blocked; define policy: edits cancel composition or are applied after).
- Underline painting in a monospace GDI host: draw composition text with an underline brush; type-check only.
- DPI: metrics are a trait object; `set_metrics` generics vs `Box<dyn TextMetrics>` - choose the least invasive.
- Caret clamp at a line boundary after re-layout.

## Rollback
Revert the commit; no behavior depends on it.
