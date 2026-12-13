# KU-win-042 plan

## Approach A (chosen)
- kern-core: keep `WidgetKind::Image { destination, title, alt }` (add a resolved source only in the shell, not the core).
- kern-layout: add a defaulted `TextMetrics::widget_size(&WidgetKind) -> WidgetSize { width: f32, height: f32 }` (default one line height, one display unit). Wrapping reserves the height for the widget's line (a widget taller than a line gets extra lines whose source range is the widget range). This keeps mock metrics tests unchanged by default.
- kern-shell:
  - `image.rs`: `ImageStore` cache keyed by canonical path + mtime + size; decode PNG via the `png` crate (pure Rust) and JPEG via `jpeg-decoder` if added; RGBA8 buffer; max dimension cap (e.g. 4096) and scale to fit the readable column width.
  - Resolve relative paths against the document's parent dir; reject non-file schemes (`http`, `https`, `data`).
  - `ImageMetrics<M>` implements `TextMetrics` by delegating and answering `widget_size` from the store (decode at layout time, cached).
  - GDI paint: `StretchDIBits` the RGBA (converted to BGRA/BGRX) into the widget rect, clipped.
  - Paint plan: `ImagePaint { rect, source }` or the existing widget run extended with the resolved rect.
- Tests per the brief.

## Approach B (rejected)
- Full WIC-based decode: Windows-only and untestable on Linux; a pure-Rust decoder keeps the logic portable and testable, with the same bytes painted on Windows.

## Risks
- Layout height reservation interacts with the height summary and hit testing (a tall image occupies several lines).
- Decode cost during layout: cache and cap.
- GDI pixel format (top-down DIB, BGRX, alpha handling).
- Path traversal policy.
- Memory: cap image size and cache entries.

## Rollback
Revert the commit; the placeholder path remains.
