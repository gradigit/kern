# KU-win-026 plan

## Approach A (chosen)
- kern-layout: `LayoutView`/`Layout` exposes `stops(line) -> Vec<Stop { source: usize, display: usize, x: f32, affinity }>` built from the shaped clusters and break positions (single source of truth).
- kern-view: `EditorState` exposes the stops for a line (or a range), used by composition paint and shell.
- kern-shell: `line_runs` and `line_stops` consume the stops; `composition_paint` uses shaped cluster advances.
- `CachingMetrics<M> { inner: M, advances: RefCell<HashMap<(u64, char), f32>>, shaped: RefCell<HashMap<u64, ShapedRun>>, hits, misses }` implementing `TextMetrics`; `&self` methods with interior mutability (documented thread model).
- GDI fixes in `cfg(windows)`: one `HFONT` for both measure and paint, `TextOutW` at `baseline`, `IntersectClipRect` to the client, reuse the back-buffer bitmap and brushes across paints, and per-style font variants (bold/italic).
- Golden: shaped paint plan with `ReplayMetrics`.

## Approach B (rejected)
- Duplicating the stop computation in shell: exactly the inconsistency being fixed.

## Risks
- The stop walk must include hidden-run boundaries and widget atoms; the differential test is the guard.
- `CachingMetrics` with `RefCell` is `!Sync`; document that it is per-thread (or use `Mutex` if needed).
- GDI object lifetime: reuse requires careful create/destroy in `WM_CREATE`/`WM_DESTROY`; type-check only.
- Font variant selection per run.

## Rollback
Revert the commit; per-char paths remain.
