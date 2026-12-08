# KU-win-008 finding triage (2026-12-07)

## Accepted (fix now)
- **F-TR-001 / F-AR-001 (S1/S3)** An escape inside a hidden marker (link/image destination, title, reference label) leaks into display text and into `LinkInfo::text` / widget alt. Repro: `[wiki](https://en.wikipedia.org/wiki/Foo_\(bar\))` displays `wiki()`; `![alt](a\*b)` gives alt `"alt*"`. Fix: keep an escape's content only when it overlaps an enclosing frame's content. Add both repros as regression tests.
- **F-TR-002 / F-RR-001 (S2/S4)** Span-only entry points (and every cache miss) build the full tree, link payloads, and flattened text, then discard them: `inline_parse_ms` +47% to +63% vs HEAD. Fix: restore a span-only fast path for `parse_inlines*` that does not construct nodes/links/text, sharing the same event-folding logic so output cannot diverge. Verify span output is byte-identical and measure back to baseline.
- **F-TR-003 / F-TR-004 / F-AR-003 (S3)** The decoration tests have no semantic oracle (the displayed-text property is tautological given tiling). Add an independent oracle comparing visible text against pulldown's own text events for a curated corpus, and document that `Text` pieces are raw source for v1 (entities/code normalization not yet represented).
- **F-AR-002 (S4)** Revealed markers of adjacent nodes merge, making piece identity caret-dependent. Either make merging stable or document the behavior and drop the range-equality claim.
- **F-AR-004 (S4)** Reference-definition blocks decorate as fully visible text; document as deferred to block-level decoration v2.

## Deferred
- **F-TR-005..008 (S4)** Node size (88 vs 24 bytes), per-node Vecs, repeated `LinkTarget` clones, epoch/destination source mixing, `decorate` input trust, enum extensibility.
- Block-level hiding, widget payloads, decoration cache, viewport display map - next units per the brainstorm.

## Rejected
- None.
