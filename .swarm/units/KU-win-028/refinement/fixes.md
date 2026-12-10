# KU-win-028 finding triage (2026-12-11)

## Accepted (fix now)
- **F-AR-001 (S3)** Palette-only changes (Theme, Readable width) go through `ConfigMetrics::with_config`, recreating the GDI font and re-laying out the whole document; a font failure blocks a change that needs no metrics. Fix: only font size and tab width touch metrics; theme/readable-width changes just swap the palette.
- **F-TR-002 / F-AR-002 (S3/low high-confidence)** A theme change with a read-only config commits the palette but never emits the effect the host uses to rebuild retained GDI brushes, so the painter's stale-brush `debug_assert` panics in debug and release rebuilds brushes per frame. Fix: a palette-changed effect/host path that always rebuilds brushes (or make the painter own brush refresh).
- **F-TR-001 (Medium, low confidence)** Ctrl+, may toggle twice because `WM_CHAR ','` is not suppressed after `WM_KEYDOWN`. Fix: suppress the char after handling the shortcut.
- **F-TR-004 (Low)** Per-step fsync'd save plus full relayout; tab width costs the same as font size (report names only font). Fix: coalesce/debounce saves (idle or sheet close), and correct the report.
- **F-TR-003 (Low)** One modal warning box per adjustment on a read-only config. Fix: warn once per sheet open.
- **F-TR-005 / F-AR S4s** IME stays live over the modal sheet (cancel composition on open; drop late commits after close); footer/row text drawn outside the panel at modest widths; High-Contrast panel invisible; swallowed scrollbar drag never re-synced; seeded oracle ignores value changes and the modal boundary; stale API docs; hand-maintained `ALL`/`SHEET_THEMES`; report overstatements.

## Deferred
- Dedicated chrome palette roles (panel/border/focus/disabled), apply-on-close vs immediate, mouse editing of the sheet, readable-width layout insets, custom palette persistence/editor - next settings unit.
- Link handling, status line, quick open, outline, tabs, images, math/mermaid, DirectWrite backend, benchmark packet, Windows bring-up - later units.

## Rejected
- None.
