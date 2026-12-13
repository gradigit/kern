# KU-win-041 finding triage (2026-12-13)

## Accepted (fix now)
- **F-AR-001 (S2)** The paint plan carries only inline styles, while layout shapes with the block base style (`base.union(...)`): fenced-code lines are measured in Consolas but painted in Segoe UI Regular, headings measured bold but painted regular. Caret, selection and hit testing then disagree with the glyphs. Fix: carry the resolved style (or the block base style) in the paint plan and paint with exactly the metrics that measured the run. Add a probe test (code-block run reports code/Consolas).
- **F-AR-002 (S3)** A per-run cluster-conversion failure makes `FallbackMetrics` return GDI advances while the painter still draws with DirectWrite - a hybrid line. Fix: on any per-run fallback, fall back coherently for the whole line/frame (or paint with the same metrics that measured). Correct the report.
- **F-AR-003 / F-RR-001 (S3)** `KERN_TEXT_BACKEND=gdi` is ignored by `FallbackMetrics::with_config`, so a settings change silently re-enables DirectWrite and the render log is not updated. Fix.
- **F-AR-004 (S3)** When the paint target/layout fails, GDI monospace text is drawn at DirectWrite-measured coordinates, and `path()` can report DirectWrite while painting is permanently GDI. Fix: make the backend switch atomic for measure+paint and report the actual paint path.
- **F-RR-002 (S4)** The cached DWrite paint target isn't dropped on fallback despite its comment. Fix.
- **F-RR-003 / F-AR-007 (S4)** `widget_advance` lacks the GDI fallback the other methods have. Fix.
- **F-TR (Medium/Low)** Tab-bearing paint runs are shaped as one layout (tabs need their own advance handling); add a native Windows test of the DirectWrite metrics; fallback-font baseline compensation; pixel-snapping intent vs code.
- **F-RR-004/005 / F-AR-008 (S4)** Record baseline-capture provenance; correct the report build time; strengthen the one-directional alignment evidence.

## Deferred
- Bidi/RTL, `IDWriteTextAnalyzer1` break opportunities, block base style in the general paint model beyond this fix, per-style vertical metrics, IME under DWrite, DPI rebuild - later units.
- Images/math/Mermaid, accessibility, installer/signing - later units.

## Rejected
- None.
