# KU-win-057 brief

## Objective
Cut decoration, display-map and math-normalization allocation traffic on the
cold layout path at 37.9 MB without changing any piece, display entry, line,
height, rendering or golden output: compact decoration pieces, reuse
decoration scratch/output buffers across blocks, make layout claim
subtraction and segment visiting allocation-free on common paths, pre-size
display-map entries, and collapse already-collapsed math text in place.

## Why
After KU-win-056 the engine still allocated 19.86 times and 6,474.6 MB per
full `LayoutEngine::new` (5,381,628 allocations, 270,960 blocks). The
per-block probe showed decoration at 4.63 allocs / 3,778 B per block and
display map at 6.362 allocs / 4,163 B per block, with large blocks
(paragraphs, tables) paying for transient claims, segment/overlay vectors,
line tables, decoration output and display entries, while math normalization
always rebuilt its output string even when the rendered text was already
collapsed.

## File scope
- OWN: `windows/crates/kern-core/src/cache.rs`, `decoration.rs`, `display.rs`, `lib.rs`, `math.rs`,
  `windows/crates/kern-core/tests/block_decoration.rs`, `tests/spec_conformance.rs`,
  `windows/crates/kern-layout/src/engine.rs`, `layout.rs`,
  `.swarm/units/KU-win-057/**`
- DENY: everything else

## Acceptance criteria
- AC-1: `DecorationPiece` is compact (widgets boxed), `DecorationScratch`
  reuses line/claim/inline pieces across blocks and `decorate_into` /
  `decorate_block_with_source_into` write into caller-owned output buffers
  while the returning APIs stay source-compatible.
- AC-2: Decoration common paths avoid per-block temporary allocations:
  `BlockLine` borrow-free line table, in-place disjoint-claim merging and
  widget subtraction, stack-backed `visit_segments` with heap fallback,
  stable equal-range child order, and reusable inline scratch in
  `InlineCache`.
- AC-3: Display-map entries are pre-sized for newlines and owned pieces are
  consumed without cloning; multi-newline, CRLF and widget-newline behavior
  matches the previous map exactly. Math `collapse_whitespace` keeps the
  existing allocation when text is already collapsed and collapses slow-path
  text without extra temporaries.
- AC-4: Layout threads one reusable decoration output buffer through
  `WrapScratch` -> `block_map` -> `DisplayMap::from_pieces_owned` across all
  blocks of a build.
- AC-5: Regression tests cover compact pieces/boxed widgets, wide/equal-range
  segment visiting, randomized claim merging/subtraction, `*_into` scratch
  reuse equivalence, display newline/CRLF/widget splits and math
  whitespace fast/slow/pointer-stability; workspace tests, host + GNU
  clippy, GNU check and fmt are clean.
- AC-6: Paired allocation probes on the 37.9 MB fixture show material
  allocation/byte reduction with identical output (`blocks 270960 lines
  547440 height 11095800.000 checksum 053c2612e7444c7b`).
