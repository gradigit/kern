# KU-win-005 plan

## Approach A (chosen)
- Add `leaf: BlockKind` and `content_hash: u64` to `Block`; keep `containers: Vec<Container>` (already exposed) and add a `container_path()` accessor.
- Inline spans: use `pulldown-cmark` with `into_offset_iter()` on the block's source slice, map inline events (Emphasis, Strong, Code, Link, Image, Autolink, Strikethrough, Escape) to `InlineSpan { kind, range }` in document coordinates. This gives a correct CommonMark baseline now; a hand-written incremental inline parser can replace it later behind the same API.
- Tests: span invariants (ordered, non-overlapping, in-range), golden cases per construct, seeded fuzz over fixture slices.

## Approach B (rejected for now)
- Hand-written inline parser immediately: more code, more risk, and the span API is what the renderer needs first.

## Risks
- pulldown-cmark offset events include text events; filtering must not drop nested spans.
- Byte vs char offsets: keep document byte offsets, derive char/UTF-16 lazily.
- Content hash: must be stable and cheap (e.g. FNV-1a over the block slice).

## Rollback
Additive module; revert the commit if needed.
