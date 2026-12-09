# KU-win-021 plan

## Approach A (chosen)
- `kern-view/src/find.rs`: `FindQuery { text: String, case_sensitive: bool }` with `FindQuery::smart_case(text)`; `find_matches(haystack: &str, query: &FindQuery, cap: usize) -> Vec<Range<usize>>` returning non-overlapping byte ranges; `FindState { query, matches, active }` with `next`, `prev`, `select_active` applying a selection.
- `kern-shell` App: `find: Option<FindState>`; events `FindOpen`, `FindClose`, `FindQueryChanged(String)`, `FindNext`, `FindPrev`; `Effect::{SetFindStrip(bool), Repaint}`; opening stores the pre-find selection and shrinks the editor viewport height by the strip height; closing restores.
- `PaintPlan`: `LinePaint.hits: Vec<HitSpan { x, width, active }>` computed from the visible display ranges.
- Win32 host: paint the strip inside the client area (a simple GDI row with the query text and match count) and route keys while it is open; no child EDIT control in M0 (keyboard-driven, testable through the headless app).
- Tests per the brief with a naive reference matcher.

## Approach B (rejected for M0)
- A child `EDIT` control strip: real Win32 focus management, but it cannot be validated on this host and adds host-only complexity. Revisit on Windows.

## Risks
- Smart-case rules must match the macOS Kern convention; document them.
- Match offsets are byte ranges in the normalized buffer; selection uses them directly.
- Viewport shrink interacts with scroll anchoring; clamp.
- Unicode case-insensitive matching (`to_lowercase` can change byte lengths) - search on the lowercased haystack with an offset map, or use case-insensitive char comparison. Document the approach.

## Rollback
Revert the commit; find-bar code is additive.
