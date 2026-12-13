# KU-win-041 plan

## Approach A (chosen)
- `kern-shell/src/dwrite.rs` (`cfg(windows)`):
  - `DirectWriteMetrics { factory: IDWriteFactory, formats: HashMap<ShapeStyle, IDWriteTextFormat>, ... }` implementing `TextMetrics`:
    - `shape(text)`: create a transient `IDWriteTextLayout` for the text at the format, read `GetClusterMetrics` (DWRITE_CLUSTER_METRICS: width, length in UTF-16 units), map through `clusters_from_utf16` to UTF-8 char clusters, sum to `ShapedRun { clusters, advance }`.
    - `advance(ch)`: from a cached per-char shape or `GetDesignGlyphMetrics`; simplest: shape one char through the same path with a cache.
    - `line_height`/`ascent`: from `IDWriteTextFormat::GetFontSize` + font metrics (`IDWriteFont` metrics via the font collection) or from a layout's line metrics.
  - A painter that draws via `IDWriteTextLayout::Draw` into an `IDWriteBitmapRenderTarget` bound to the window HDC (GDI-interop render target), or by drawing each run with `DrawTextLayout` at the line origin. Start with the simplest that renders correctly.
  - `PlatformMetrics = TabbedMetrics<CachingMetrics<DirectWriteMetrics>>` with a lazy init that falls back to `GdiMetrics` on any failure; a `RENDERER` indicator for the report.
- Feature-gate `windows` crate APIs: `Win32_Graphics_DirectWrite`, `Win32_Graphics_Direct2D`, `Win32_Graphics_Dxgi`, `Win32_Foundation`, `Win32_Globalization`, `Win32_UI_WindowsAndMessaging`.

## Approach B (rejected for now)
- Direct2D full pipeline: DirectWrite + a bitmap render target is the smallest real-text step; D2D can come after.

## Risks
- COM lifetime and apartment initialization (CoInitializeEx on the UI thread).
- DWP cluster metrics are UTF-16; mapping correctness is the crux (already have `clusters_from_utf16`).
- Font fallback: DWrite's default font fallback handles missing glyphs; the family must exist (use a common family like Segoe UI for proportional and Consolas for code).
- Rendering into the existing HDC: bitmap render target clear/background/color handling.
- Cross-compiling the `windows` crate increases build time.
- Running on Windows requires syncing sources to C:\kern-build and rebuilding there; captures via the existing PrintWindow scripts.

## Rollback
Behind a runtime flag, the GDI path remains; revert the commit if needed.
