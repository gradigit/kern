# KU-win-013 finding triage (2026-12-07)

## Accepted (fix now)
- **F-AR-001 / F-TR (S2)** `offset_at_point` scans caret stops past the clicked line's end: clicking right of a line resolves to a caret on a later line. Repro: `"abcdef"` width 20, point `(21,5)` -> 3 instead of line-0 end 2. Fix: clamp x to the clicked line's display range and add the property "a point on line k resolves to an offset no further than line k" over wrapped paragraphs.
- **F-AR-002 (S3)** Fractional line heights are inconsistent: `y_for_line` is an f32-rounded prefix while `line_at_y` compares in f64, so `line_at_y(y_for_line(k)) == k-1` for many lines at height 18.4, and `y + height != next.y`. Fix: one numeric model (f64 accumulation internally or consistent quantization), make the tiling equality exact, and add fractional-height tests.
- **F-AR-003 (S3)** Empty-display visual lines are unreachable: with hidden-only blocks, `caret_rect(0)` is on a later line and clicking that line's y skips it. Define geometry for empty lines so caret_rect and point mapping agree (and give inter-block blank lines geometry).
- **F-AR-004 (S4)** Non-finite width behavior contradicts the docs (NaN -> 0, -inf acts negative, only +inf disables wrapping). Fix the behavior or the docs consistently.
- **F-TR (S3)** Affinity cannot select the end-of-previous-line caret at a soft-wrap boundary. Add an affinity-aware caret/offset API and test it.
- **F-TR (S3)** The "insertion/removal" test is a full rebuild, not a splice. Either rename/re-document it honestly or add a real splice path if cheap; full incremental layout is the next unit.

## Deferred
- Reveal-aware `Layout::build` - view unit.
- Incremental layout and reusable display maps/caches - next unit.
- Performance attribution follow-ups (Atom churn, second measurement pass, cold cache) - next unit.
- S4s: rounding/epsilon docs, NaN width doc, randomized-lane independence, integral-only mock advances, NBSP break opportunity, bench sample ordering, duplicated block source.

## Rejected
- None.
