# KU-win-035 finding triage (2026-12-12)

## Accepted (fix now)
- **F-TR-004 (Medium)** `TabbedMetrics` forwards neither `advance_styled` nor `shape_styled`, so the seam dies in the real host stack (`PlatformMetrics = TabbedMetrics<CachingMetrics<...>>`). Forward the styled hooks (and any other wrapper in the stack) and correct the report.
- **F-TR-001 (Medium)** Layout discards `DisplayKind::Text { styles }` and calls `metrics.shape`; `advance_styled`/`ShapeStyle` have no consumer outside tests and there is no `ShapeStyle::from_set(StyleSet)`. Thread the style through `push_text_atoms` (block-base style for headings/code where the display map has no carrier) and add the bridge; assert a styled run changes layout as expected.
- **F-TR-003 (Medium)** v2 fixtures lack `source: synthetic|recorded`, font identity, style, and run total, and `deny_unknown_fields` makes adding them later a version bump. Add them now as optional/defaulted fields with validation.
- **F-AR-001 (S3)** `FallbackMetrics` doesn't localize a family's kerning residual, so a Latin piece's kerning shifts the next CJK atom and the caret at the boundary (12.0 vs 10.0). Localize residuals per family piece.
- **F-AR-002 (S3)** v2 fixture validation skips the v1 tab-in-multi-char-cluster rule (a fixture validates and replays 40 while recording 18). Apply the same validation to v2.
- **F-TR-002 (Medium)** No bidi direction input; a real DWrite RTL run is rejected and the script heuristic is diagnostic-only. Add an explicit direction/bidi-level input to the converter API (or document `RtlUnsupported` as the contract until a bidi unit) and correct the docs.
- **F-TR (Low) / F-AR-003..008 (S4)** `advance_styled` not under the default `shape`; converter drops advances / allows an unbounded total; ambiguous error-ordering doc; cache text duplication + global FIFO; the randomized reference mirrors implementation policy; family-set/overlap-rule doc mismatch; fallback can return an invalid run on f32 overflow; RTL heuristic misses bidi controls; integral-float `version` reported as "no version"; `shaped()`/`to_metrics_fixture()` silently truncate mismatched arrays; the `is_valid_for` f64/f32 mismatch producing `-inf`.

## Deferred
- Style-aware vertical metrics (until a recorded golden shows a per-face delta).
- COM adapter, glyph runs, painting - after recorded goldens.
- Overlay mouse rows, New document, custom palette editor, images/math/mermaid, bring-up - later units.

## Rejected
- None.
